use crate::errores::{NO_ES_PDF, Resultado};
use crate::hoja::{Agregador, agregar_recursos, copia_de};
use crate::lectura::{caja, con_area, hijo, lista, nombre, numero, resolver};
use crate::limpieza::se_queda;
use crate::valor::{pinta_algo, se_llena, se_pierde};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;

const OCULTO: i64 = 1 << 1;
const NO_SE_VE: i64 = 1 << 5;

/// Cómo se ve una anotación y dónde.
struct Pintura {
    apariencia: ObjectId,
    caja: [f64; 4],
    /// Matriz que lleva la apariencia a su lugar en la hoja.
    lugar: [f64; 6],
    capa: Option<Object>,
}

#[derive(Default)]
pub struct Pintado {
    /// Cuántos campos decían algo que su dibujo no muestra.
    pub sin_dibujo: usize,
    /// Si algo que se veía puede quedar escondido por su capa.
    pub se_esconde: bool,
}

/// Vuelve parte de la hoja lo que se ve de cada campo y quita los campos, con su nombre y su valor.
/// Sin el `AcroForm`, que lleva a las demás páginas, algunos visores no los muestran.
pub fn pintar(
    documento: &mut Document,
    pagina: ObjectId,
    agregador: &mut Agregador,
    conservadas: &HashSet<ObjectId>,
    por_redibujar: bool,
) -> Resultado<Pintado> {
    let Ok(hoja) = documento.get_dictionary(pagina) else {
        return Ok(Pintado::default());
    };
    let (pinturas, quedan, sin_dibujo) = separar(documento, hoja, conservadas, por_redibujar);
    let mut pintado = Pintado {
        sin_dibujo,
        se_esconde: false,
    };
    if pinturas.is_empty() && quedan.is_none() {
        return Ok(pintado);
    }
    let mut recursos = copia_de(documento, hoja.get(b"Resources").ok());

    for pintura in &pinturas {
        volver_forma(documento, pintura.apariencia);
        pintado.se_esconde |= se_esconde(documento, pintura);
    }
    if let (Ok(hoja), Some(quedan)) = (documento.get_dictionary_mut(pagina), quedan) {
        hoja.set("Annots", quedan);
    }
    if !pinturas.is_empty() {
        let dibujo = dibujar(documento, &mut recursos, pinturas)?;
        agregador.agregar(documento, pagina, dibujo, recursos.into())?;
    }
    Ok(pintado)
}

/// Una apariencia se dibuja sin mirar lo que nombra su `OC` ni el color de su grupo. En una forma,
/// Firefox sí los mira: la escondería o la pondría en gris.
fn volver_forma(documento: &mut Document, apariencia: ObjectId) {
    let Ok(Object::Stream(flujo)) = documento.get_object(apariencia) else {
        return;
    };
    let con_nombre = nombre(documento, &flujo.dict, b"OC").is_some();
    let grupo = hijo(documento, &flujo.dict, b"Group").cloned();
    let sin_color = grupo.and_then(|mut grupo| grupo.remove(b"CS").map(|_| grupo));
    if let Some(Object::Stream(flujo)) = documento.objects.get_mut(&apariencia) {
        flujo.dict.set("Type", "XObject");
        flujo.dict.set("Subtype", "Form");
        if con_nombre {
            flujo.dict.remove(b"OC");
        }
        if let Some(grupo) = sin_color {
            flujo.dict.set("Group", grupo);
        }
    }
}

/// Si una capa esconde ya pintado algo que se veía: la de una anotación solo la mira Firefox, y la de
/// su dibujo, nada más el nuestro. En la hoja las miran todos.
fn se_esconde(documento: &Document, pintura: &Pintura) -> bool {
    let Ok(Object::Stream(dibujo)) = documento.get_object(pintura.apariencia) else {
        return false;
    };
    // En la hoja, la que no lleva a nada no esconde.
    let suya = pintura.capa.as_ref();
    let suya = suya.filter(|capa| resolver(documento, capa).as_dict().is_ok());
    let mut capas = suya.into_iter().chain(dibujo.dict.get(b"OC").ok());
    capas.any(|capa| !esta_encendida(documento, capa)) && pinta_algo(documento, dibujo)
}

/// Solo se sabe de una capa sola, no de un grupo.
fn esta_encendida(documento: &Document, capa: &Object) -> bool {
    let vista = documento.catalog().ok();
    let vista = vista.and_then(|de| hijo(documento, hijo(documento, de, b"OCProperties")?, b"D"));
    let apagada = vista.is_some_and(|vista| lista(documento, vista, b"OFF").contains(capa));
    !apagada
        && resolver(documento, capa).as_dict().is_ok_and(|capa| {
            let uso = hijo(documento, capa, b"Usage").and_then(|uso| hijo(documento, uso, b"View"));
            let al_ver = uso.and_then(|uso| nombre(documento, uso, b"ViewState"));
            nombre(documento, capa, b"Type") == Some(b"OCG") && al_ver != Some(b"OFF")
        })
}

/// Si en una hoja había a la vista un campo que se podía llenar.
pub fn se_podia_llenar(documento: &Document, hoja: &Dictionary) -> bool {
    lista(documento, hoja, b"Annots")
        .iter()
        .filter_map(|entrada| campo_de(documento, entrada))
        .any(|campo| a_la_vista(documento, campo) && se_llena(documento, campo))
}

fn campo_de<'a>(documento: &'a Document, anotacion: &'a Object) -> Option<&'a Dictionary> {
    let anotacion = resolver(documento, anotacion).as_dict().ok()?;
    (nombre(documento, anotacion, b"Subtype") == Some(b"Widget")).then_some(anotacion)
}

/// Lo que se pinta, de abajo arriba; las anotaciones que quedan, si alguna se va, y cuántos campos
/// a la vista dicen algo que su dibujo no muestra.
fn separar(
    documento: &Document,
    hoja: &Dictionary,
    conservadas: &HashSet<ObjectId>,
    por_redibujar: bool,
) -> (Vec<Pintura>, Option<Vec<Object>>, usize) {
    let anotaciones = lista(documento, hoja, b"Annots");
    let mut pinturas: Vec<Pintura> = Vec::new();
    let mut quedan = Vec::new();
    let mut sin_dibujo = 0;
    for entrada in anotaciones.iter().rev() {
        if let Some(campo) = campo_de(documento, entrada) {
            let pintura = pintura(documento, campo);
            let dibujo = pintura
                .as_ref()
                .and_then(|una| documento.get_object(una.apariencia).ok()?.as_stream().ok());
            let perdido =
                a_la_vista(documento, campo) && se_pierde(documento, campo, dibujo, por_redibujar);
            sin_dibujo += usize::from(perdido);
            pinturas.extend(pintura);
            continue;
        }
        // Lo que estaba debajo de algo que se pinta quedaría encima si siguiera como anotación.
        let debajo = (!pinturas.is_empty())
            .then_some(resolver(documento, entrada))
            .and_then(|anotacion| anotacion.as_dict().ok())
            .filter(|de| se_queda(documento, de, conservadas))
            .and_then(|de| pintura(documento, de))
            .filter(|una| pinturas.iter().any(|otra| se_cruzan(una.caja, otra.caja)));
        match debajo {
            Some(pintura) => pinturas.push(pintura),
            None => quedan.push(entrada.clone()),
        }
    }
    pinturas.reverse();
    quedan.reverse();
    let quedan = (quedan.len() < anotaciones.len()).then_some(quedan);
    (pinturas, quedan, sin_dibujo)
}

fn se_cruzan(una: [f64; 4], otra: [f64; 4]) -> bool {
    una[0] < otra[2] && otra[0] < una[2] && una[1] < otra[3] && otra[1] < una[3]
}

fn no_se_ve(documento: &Document, anotacion: &Dictionary) -> bool {
    anotacion
        .get(b"F")
        .and_then(|banderas| resolver(documento, banderas).as_i64())
        .is_ok_and(|banderas| banderas & (OCULTO | NO_SE_VE) != 0)
}

fn a_la_vista(documento: &Document, campo: &Dictionary) -> bool {
    !no_se_ve(documento, campo) && caja(documento, campo.get(b"Rect").ok()).is_some()
}

/// `None` si la anotación no se ve o no trae apariencia.
fn pintura(documento: &Document, anotacion: &Dictionary) -> Option<Pintura> {
    if no_se_ve(documento, anotacion) {
        return None;
    }
    let apariencias = resolver(documento, anotacion.get(b"AP").ok()?)
        .as_dict()
        .ok()?;
    let mut normal = apariencias.get(b"N").ok()?;
    if let Object::Dictionary(estados) = resolver(documento, normal) {
        normal = estados.get(nombre(documento, anotacion, b"AS")?).ok()?;
    }
    let Ok((Some(apariencia), Object::Stream(flujo))) = documento.dereference(normal) else {
        return None;
    };
    if !matches!(
        nombre(documento, &flujo.dict, b"Subtype"),
        None | Some(b"Form")
    ) {
        return None;
    }
    let destino = caja(documento, anotacion.get(b"Rect").ok())?;
    Some(Pintura {
        apariencia,
        caja: destino,
        lugar: encajar(caja_dibujada(documento, &flujo.dict)?, destino)?,
        capa: anotacion.get(b"OC").ok().cloned(),
    })
}

/// El rectángulo que ocupa la apariencia después de su propia matriz.
fn caja_dibujada(documento: &Document, forma: &Dictionary) -> Option<[f64; 4]> {
    let [izquierda, abajo, derecha, arriba] = caja(documento, forma.get(b"BBox").ok())?;
    let [a, b, c, d, e, f] = matriz(documento, forma)?;
    let esquinas = [
        (izquierda, abajo),
        (derecha, abajo),
        (izquierda, arriba),
        (derecha, arriba),
    ]
    .map(|(x, y)| (a * x + c * y + e, b * x + d * y + f));
    let menor = |de: fn((f64, f64)) -> f64| esquinas.map(de).into_iter().fold(f64::MAX, f64::min);
    let mayor = |de: fn((f64, f64)) -> f64| esquinas.map(de).into_iter().fold(f64::MIN, f64::max);
    con_area([
        menor(|punto| punto.0),
        menor(|punto| punto.1),
        mayor(|punto| punto.0),
        mayor(|punto| punto.1),
    ])
}

fn matriz(documento: &Document, forma: &Dictionary) -> Option<[f64; 6]> {
    let Ok(escrita) = forma.get(b"Matrix") else {
        return Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    };
    let numeros: Option<Vec<f64>> = resolver(documento, escrita)
        .as_array()
        .ok()?
        .iter()
        .map(|valor| numero(documento, valor))
        .collect();
    numeros?.try_into().ok()
}

fn encajar(dibujada: [f64; 4], destino: [f64; 4]) -> Option<[f64; 6]> {
    let ancho = (destino[2] - destino[0]) / (dibujada[2] - dibujada[0]);
    let alto = (destino[3] - destino[1]) / (dibujada[3] - dibujada[1]);
    let lugar = [
        ancho,
        0.0,
        0.0,
        alto,
        destino[0] - ancho * dibujada[0],
        destino[1] - alto * dibujada[1],
    ];
    lugar
        .iter()
        .all(|numero| numero.is_finite())
        .then_some(lugar)
}

fn dibujar(
    documento: &Document,
    recursos: &mut Dictionary,
    pinturas: Vec<Pintura>,
) -> Resultado<Vec<u8>> {
    let apariencias = pinturas.iter().map(|pintura| pintura.apariencia.into());
    let apariencias = agregar_recursos(documento, recursos, "XObject", "PaisaCampo", apariencias);
    let capas = pinturas.iter().filter_map(|pintura| pintura.capa.clone());
    let mut capas =
        agregar_recursos(documento, recursos, "Properties", "PaisaCapa", capas).into_iter();
    let mut operaciones = Vec::new();
    for (pintura, apariencia) in pinturas.into_iter().zip(apariencias) {
        let capa = pintura.capa.and_then(|_| capas.next());
        let con_capa = capa.is_some();
        operaciones
            .extend(capa.map(|capa| Operation::new("BDC", vec!["OC".into(), Object::Name(capa)])));
        operaciones.extend([
            Operation::new("q", Vec::new()),
            Operation::new("cm", pintura.lugar.map(Object::from).to_vec()),
            Operation::new("Do", vec![Object::Name(apariencia)]),
            Operation::new("Q", Vec::new()),
        ]);
        operaciones.extend(con_capa.then(|| Operation::new("EMC", Vec::new())));
    }
    let contenido = Content {
        operations: operaciones,
    };
    contenido.encode().map_err(|_| NO_ES_PDF)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use lopdf::{Stream, dictionary};

    fn pintar_todo(documento: &mut Document, hoja: ObjectId) -> usize {
        let conservadas = HashSet::from([hoja]);
        pintar(
            documento,
            hoja,
            &mut Agregador::default(),
            &conservadas,
            false,
        )
        .unwrap()
        .sin_dibujo
    }

    fn lados(lados: [f64; 4]) -> Object {
        lados.map(Object::from).to_vec().into()
    }

    /// Una hoja con un campo de `[100 200 300 240]` y la apariencia que se pide.
    fn hoja_con(forma: Dictionary, cambios: Dictionary) -> (Document, ObjectId) {
        let mut documento = Document::with_version("1.7");
        let apariencia = documento.add_object(Stream::new(forma, b"0 0 9 9 re f".to_vec()));
        let mut campo = dictionary! {
            "Subtype" => "Widget",
            "T" => Object::string_literal("nombre"),
            "Rect" => lados([300.0, 240.0, 100.0, 200.0]),
            "AP" => dictionary! { "N" => apariencia },
        };
        campo.extend(&cambios);
        let liga = dictionary! { "Subtype" => "Link" };
        let hoja = documento.add_object(dictionary! {
            "Type" => "Page",
            "Annots" => vec![campo.into(), liga.into()],
        });
        (documento, hoja)
    }

    /// Lo que se dibujó encima de la hoja; nada si el campo no se ve.
    fn pintado(forma: Dictionary, cambios: Dictionary) -> Option<Vec<Operation>> {
        let (mut documento, id) = hoja_con(forma, cambios);
        pintar_todo(&mut documento, id);
        let hoja = documento.get_dictionary(id).unwrap();
        assert_eq!(lista(&documento, hoja, b"Annots").len(), 1);
        let dibujo = lista(&documento, hoja, b"Contents").last()?;
        let dibujo = resolver(&documento, dibujo).as_stream().unwrap();
        Some(Content::decode(&dibujo.content).unwrap().operations)
    }

    fn forma(caja: [f64; 4]) -> Dictionary {
        dictionary! { "BBox" => lados(caja) }
    }

    #[test]
    fn la_apariencia_llena_el_rectangulo_del_campo() {
        let mut girada = forma([0.0, 0.0, 40.0, 200.0]);
        let cuarto = [0, 1, -1, 0, 200, 0].map(Object::from).to_vec();
        girada.set("Matrix", cuarto);
        let casos = [
            (
                forma([0.0, 0.0, 200.0, 40.0]),
                [1.0, 0.0, 0.0, 1.0, 100.0, 200.0],
            ),
            (
                forma([10.0, 10.0, 110.0, 90.0]),
                [2.0, 0.0, 0.0, 0.5, 80.0, 195.0],
            ),
            (girada, [1.0, 0.0, 0.0, 1.0, 100.0, 200.0]),
        ];
        for (forma, esperado) in casos {
            let operaciones = pintado(forma, Dictionary::new()).unwrap();
            let lugar: Vec<f64> = operaciones[1]
                .operands
                .iter()
                .map(|numero| numero.as_float_f64().unwrap())
                .collect();
            assert_eq!(lugar, esperado);
            assert_eq!(operaciones[2].operator, "Do");
        }
    }

    #[test]
    fn lo_que_no_se_ve_no_se_pinta() {
        let sin_ver = [
            dictionary! { "F" => 2 },
            dictionary! { "F" => 36 },
            dictionary! { "AP" => Object::Null },
            dictionary! { "Rect" => lados([1.0, 1.0, 1.0, 9.0]) },
        ];
        for cambios in sin_ver {
            assert!(
                pintado(forma([0.0, 0.0, 9.0, 9.0]), cambios.clone()).is_none(),
                "{cambios:?}"
            );
        }
        let rotas = [
            Dictionary::new(),
            forma([0.0; 4]),
            dictionary! { "BBox" => lados([0.0, 0.0, 9.0, 9.0]), "Matrix" => vec![0.into(); 6] },
            dictionary! { "BBox" => lados([0.0, 0.0, 9.0, 9.0]), "Subtype" => "Image" },
        ];
        for rota in rotas {
            assert!(
                pintado(rota.clone(), Dictionary::new()).is_none(),
                "{rota:?}"
            );
        }
        assert!(pintado(forma([0.0, 0.0, 9.0, 9.0]), dictionary! { "F" => 4 }).is_some());
    }

    #[test]
    fn una_casilla_se_pinta_en_el_estado_que_tiene() {
        let (mut documento, id) = hoja_con(forma([0.0, 0.0, 9.0, 9.0]), Dictionary::new());
        let marcada = documento.add_object(Stream::new(forma([0.0, 0.0, 9.0, 9.0]), Vec::new()));
        let casilla = |estado: Object| {
            let estados = dictionary! { "Si" => marcada };
            let mut casilla = dictionary! {
                "Subtype" => "Widget",
                "Rect" => lados([0.0, 0.0, 9.0, 9.0]),
                "AP" => dictionary! { "N" => estados },
            };
            casilla.set("AS", estado);
            Object::from(casilla)
        };
        let casillas = vec![
            casilla("Off".into()),
            casilla("Si".into()),
            casilla(Object::Null),
        ];
        let hoja = documento.get_dictionary_mut(id).unwrap();
        hoja.set("Annots", casillas);
        pintar_todo(&mut documento, id);
        let recursos = documento.get_dictionary(id).unwrap().get(b"Resources");
        let formas = recursos
            .unwrap()
            .as_dict()
            .unwrap()
            .get(b"XObject")
            .unwrap();
        assert_eq!(formas.as_dict().unwrap().len(), 1);
        let forma = documento.get_object(marcada).unwrap().as_stream().unwrap();
        assert_eq!(forma.dict.get(b"Subtype").unwrap(), &Object::from("Form"));
    }

    /// De varias anotaciones iguales salvo por su clase y su lugar: cuáles se pintan y cuáles quedan.
    fn repartidas(anotaciones: &[(&str, [f64; 4])]) -> (Vec<String>, Vec<usize>) {
        let mut documento = Document::with_version("1.7");
        let todas: Vec<Object> = (0..)
            .zip(anotaciones)
            .map(|(numero, &(clase, lugar))| {
                let forma = Stream::new(forma([0.0, 0.0, 9.0, 9.0]), Vec::new());
                let apariencia = dictionary! { "N" => documento.add_object(forma) };
                let anotacion = dictionary! {
                    "Subtype" => clase, "Rect" => lados(lugar), "AP" => apariencia, "NM" => numero,
                };
                anotacion.into()
            })
            .collect();
        let id = documento.add_object(dictionary! { "Type" => "Page", "Annots" => todas });
        pintar_todo(&mut documento, id);
        let hoja = documento.get_dictionary(id).unwrap();
        let quedan = lista(&documento, hoja, b"Annots");
        let quedan = quedan.iter().map(|una| {
            let numero = una.as_dict().unwrap().get(b"NM").unwrap().as_i64();
            numero.unwrap() as usize
        });
        let dibujo = lista(&documento, hoja, b"Contents").last();
        let lugares = dibujo.map_or_else(Vec::new, |dibujo| {
            let dibujo = resolver(&documento, dibujo).as_stream().unwrap();
            let operaciones = Content::decode(&dibujo.content).unwrap().operations;
            let lugares = operaciones.iter().filter(|una| una.operator == "cm");
            lugares
                .map(|una| una.operands[4].as_float_f64().unwrap().to_string())
                .collect()
        });
        (lugares, quedan.collect())
    }

    #[test]
    fn lo_que_estaba_debajo_de_un_campo_se_pinta_antes_que_el() {
        let en = |x: f64| [x, 0.0, x + 9.0, 9.0];
        let caso = |anotaciones: &[(&str, [f64; 4])], pintadas: &[&str], quedan: &[usize]| {
            let (lugares, siguen) = repartidas(anotaciones);
            assert_eq!(lugares, pintadas, "{anotaciones:?}");
            assert_eq!(siguen, quedan, "{anotaciones:?}");
        };
        caso(&[("Stamp", en(1.0)), ("Widget", en(5.0))], &["1", "5"], &[]);
        caso(&[("Widget", en(5.0)), ("Stamp", en(1.0))], &["5"], &[1]);
        caso(&[("Stamp", en(50.0)), ("Widget", en(5.0))], &["5"], &[0]);
        // La de hasta abajo solo toca a la de en medio, pero también quedaría encima de ella.
        let tres = [
            ("Stamp", en(20.0)),
            ("Stamp", en(13.0)),
            ("Widget", en(5.0)),
        ];
        caso(&tres, &["20", "13", "5"], &[]);
        caso(&[("Stamp", en(1.0)), ("Stamp", en(1.0))], &[], &[0, 1]);
        caso(
            &[("FileAttachment", en(1.0)), ("Widget", en(1.0))],
            &["1"],
            &[0],
        );
    }

    #[test]
    fn cuenta_los_campos_a_la_vista_cuyo_dibujo_no_muestra_su_valor() {
        let valor = |clase: &str, valor: Object, banderas: i64| {
            let mut campo = dictionary! { "FT" => clase, "V" => valor, "F" => banderas };
            campo.set("AP", Object::Null);
            campo
        };
        let hola = || Object::string_literal("hola");
        let casos = [
            (valor("Tx", hola(), 4), 1),
            (valor("Ch", vec![hola()].into(), 0), 1),
            (valor("Tx", hola(), 2), 0),
            (valor("Tx", hola(), 32), 0),
            (valor("Btn", "Si".into(), 0), 1),
            (valor("Btn", "Si".into(), 2), 0),
            (valor("Btn", "Off".into(), 0), 0),
            (valor("Tx", Object::string_literal(""), 0), 0),
            (valor("Ch", Vec::new().into(), 0), 0),
            (valor("Tx", Object::Null, 0), 0),
        ];
        for (campo, esperado) in casos {
            let (mut documento, id) = hoja_con(Dictionary::new(), campo.clone());
            assert_eq!(pintar_todo(&mut documento, id), esperado, "{campo:?}");
        }
        let solo_un_fondo = dictionary! { "FT" => "Tx", "V" => hola() };
        let (mut documento, id) = hoja_con(forma([0.0, 0.0, 9.0, 9.0]), solo_un_fondo);
        assert_eq!(pintar_todo(&mut documento.clone(), id), 1);
        for objeto in documento.objects.values_mut() {
            if let Object::Stream(flujo) = objeto {
                flujo.set_content(b"(hola) Tj".to_vec());
            }
        }
        assert_eq!(pintar_todo(&mut documento, id), 0);

        let (mut documento, id) = hoja_con(Dictionary::new(), Dictionary::new());
        let padre = documento.add_object(dictionary! { "FT" => "Tx", "V" => hola() });
        let campo = dictionary! {
            "Subtype" => "Widget", "Parent" => padre, "Rect" => lados([0.0, 0.0, 9.0, 9.0]),
        };
        let hoja = documento.get_dictionary_mut(id).unwrap();
        hoja.set("Annots", vec![campo.into()]);
        assert_eq!(pintar_todo(&mut documento, id), 1);
    }

    #[test]
    fn un_campo_en_una_capa_sigue_en_su_capa() {
        let capa = Object::Reference((99, 0));
        let operaciones = pintado(forma([0.0, 0.0, 9.0, 9.0]), dictionary! { "OC" => capa });
        let operaciones = operaciones.unwrap();
        let orden: Vec<&str> = operaciones
            .iter()
            .map(|una| una.operator.as_str())
            .collect();
        assert_eq!(orden, ["BDC", "q", "cm", "Do", "Q", "EMC"]);
        assert_eq!(operaciones[0].operands, ["OC".into(), "PaisaCapa".into()]);
    }
}
