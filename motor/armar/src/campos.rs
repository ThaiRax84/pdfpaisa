use crate::errores::{NO_ES_PDF, Resultado};
use crate::hoja::{Agregador, agregar_recursos, copia_de};
use crate::lectura::{caja, con_area, lista, nombre, numero, resolver};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};

const OCULTO: i64 = 1 << 1;
const NO_SE_VE: i64 = 1 << 5;

/// Cómo se ve un campo y dónde.
struct Pintura {
    apariencia: ObjectId,
    /// Matriz que lleva la apariencia a su lugar en la hoja.
    lugar: [f64; 6],
    capa: Option<Object>,
}

/// Vuelve parte de la hoja lo que se ve de cada campo y quita los campos, con su nombre y su valor.
/// Sin el `AcroForm`, que lleva a las demás páginas, algunos visores no los muestran.
pub fn pintar(
    documento: &mut Document,
    pagina: ObjectId,
    agregador: &mut Agregador,
) -> Resultado<()> {
    let Ok(hoja) = documento.get_dictionary(pagina) else {
        return Ok(());
    };
    let es_campo = |anotacion: &&Object| {
        resolver(documento, anotacion)
            .as_dict()
            .is_ok_and(|anotacion| nombre(documento, anotacion, b"Subtype") == Some(b"Widget"))
    };
    let (campos, otras): (Vec<&Object>, Vec<&Object>) =
        lista(documento, hoja, b"Annots").iter().partition(es_campo);
    if campos.is_empty() {
        return Ok(());
    }
    let pinturas: Vec<Pintura> = campos
        .into_iter()
        .filter_map(|campo| pintura(documento, resolver(documento, campo).as_dict().ok()?))
        .collect();
    let otras: Vec<Object> = otras.into_iter().cloned().collect();
    let mut recursos = copia_de(documento, hoja.get(b"Resources").ok())?;

    for pintura in &pinturas {
        if let Some(Object::Stream(flujo)) = documento.objects.get_mut(&pintura.apariencia) {
            flujo.dict.set("Type", "XObject");
            flujo.dict.set("Subtype", "Form");
        }
    }
    if let Ok(hoja) = documento.get_dictionary_mut(pagina) {
        hoja.set("Annots", otras);
    }
    if pinturas.is_empty() {
        return Ok(());
    }
    let dibujo = dibujar(documento, &mut recursos, pinturas)?;
    agregador.agregar(documento, pagina, dibujo, recursos.into())
}

/// `None` si el campo no se ve.
fn pintura(documento: &Document, campo: &Dictionary) -> Option<Pintura> {
    let banderas = campo
        .get(b"F")
        .and_then(|banderas| resolver(documento, banderas).as_i64())
        .unwrap_or(0);
    if banderas & (OCULTO | NO_SE_VE) != 0 {
        return None;
    }
    let apariencias = resolver(documento, campo.get(b"AP").ok()?).as_dict().ok()?;
    let mut normal = apariencias.get(b"N").ok()?;
    if let Object::Dictionary(estados) = resolver(documento, normal) {
        normal = estados.get(nombre(documento, campo, b"AS")?).ok()?;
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
    let destino = caja(documento, campo.get(b"Rect").ok())?;
    Some(Pintura {
        apariencia,
        lugar: encajar(caja_dibujada(documento, &flujo.dict)?, destino)?,
        capa: campo.get(b"OC").ok().cloned(),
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
    let apariencias = agregar_recursos(documento, recursos, "XObject", "PaisaCampo", apariencias)?;
    let capas = pinturas.iter().filter_map(|pintura| pintura.capa.clone());
    let mut capas =
        agregar_recursos(documento, recursos, "Properties", "PaisaCapa", capas)?.into_iter();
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
        pintar(&mut documento, id, &mut Agregador::default()).unwrap();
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
        pintar(&mut documento, id, &mut Agregador::default()).unwrap();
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
