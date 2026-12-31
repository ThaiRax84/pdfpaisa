use crate::errores::{DEMASIADO_GRANDE, Resultado, SIN_ESA_PAGINA};
use crate::lectura::{completo, resolver};
use crate::palabras::Trozos;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};
use std::collections::{BTreeMap, HashMap};

// Un contenido repetido en la lista multiplica los suyos: sin tope, unos bytes pedirían gigas.
const TOPE_ABIERTOS: i64 = 1 << 20;

/// Lo que un contenido hace con la pila de estados que manejan `q` y `Q`.
#[derive(Clone, Copy, Default)]
struct Pila {
    /// Hasta dónde baja: cada `Q` sin su `q` resta uno.
    minimo: i64,
    /// Cómo queda al final.
    neto: i64,
}

/// El único lugar que agrega contenido a una hoja.
#[derive(Default)]
pub struct Agregador {
    pilas: HashMap<ObjectId, Option<Pila>>,
    /// Los contenidos sin sus `Q` sobrantes: cuáles sobran depende de los `q` abiertos al llegar.
    corregidos: HashMap<(ObjectId, i64), ObjectId>,
    abre: Option<ObjectId>,
    /// Los que cierran la hoja, por cuántos `q` cierran.
    cierran: BTreeMap<usize, ObjectId>,
}

impl Agregador {
    /// Pone `dibujo` encima de la hoja y a salvo de lo que hagan los contenidos que ya tenía.
    pub fn agregar(
        &mut self,
        documento: &mut Document,
        pagina: ObjectId,
        dibujo: Vec<u8>,
        recursos: Object,
    ) -> Resultado<()> {
        let originales = originales(documento, pagina)?;
        let (originales, abiertos) = match self.sin_sobrantes(documento, &originales)? {
            Some(corregidos) => corregidos,
            None => (originales, 0),
        };
        if abiertos > TOPE_ABIERTOS {
            return Err(DEMASIADO_GRANDE);
        }
        let por_cerrar = usize::try_from(abiertos + 1).map_err(|_| DEMASIADO_GRANDE)?;
        let abre = match self.abre {
            Some(abre) => abre,
            None => *self.abre.insert(crear(documento, plano(b"q\n".to_vec()))?),
        };
        let cierra = match self.cierran.get(&por_cerrar) {
            Some(&cierra) => cierra,
            None => {
                let cierra = [b"\n".as_slice(), &b"Q\n".repeat(por_cerrar)].concat();
                let cierra = crear(documento, plano(cierra))?;
                self.cierran.insert(por_cerrar, cierra);
                cierra
            }
        };
        let dibujo = crear(documento, plano(dibujo))?;
        let mut contenidos = vec![Object::Reference(abre)];
        contenidos.extend(originales);
        contenidos.extend([cierra.into(), dibujo.into()]);
        let hoja = documento
            .get_dictionary_mut(pagina)
            .map_err(|_| SIN_ESA_PAGINA)?;
        hoja.set("Contents", contenidos);
        hoja.set("Resources", recursos);
        Ok(())
    }

    /// Los contenidos sin los `Q` que ningún `q` abrió, que los visores ignoran, y cuántos `q`
    /// dejan abiertos. `None` si alguno no se puede leer.
    fn sin_sobrantes(
        &mut self,
        documento: &mut Document,
        contenidos: &[Object],
    ) -> Resultado<Option<(Vec<Object>, i64)>> {
        let mut corregidos = Vec::with_capacity(contenidos.len());
        let mut abiertos = 0;
        for contenido in contenidos {
            let Ok((Some(id), Object::Stream(flujo))) = documento.dereference(contenido) else {
                corregidos.push(contenido.clone());
                continue;
            };
            // Muchas hojas pueden compartir un contenido enorme: cada uno se lee una vez.
            let suya = self
                .pilas
                .entry(id)
                .or_insert_with(|| pila_en(&completo(documento, flujo)?));
            let Some(pila) = *suya else {
                return Ok(None);
            };
            let sobran = (-(abiertos + pila.minimo)).max(0);
            if sobran == 0 {
                corregidos.push(contenido.clone());
            } else {
                let corregido = match self.corregidos.get(&(id, abiertos)) {
                    Some(&corregido) => corregido,
                    None => {
                        let Some(leido) = completo(documento, flujo) else {
                            return Ok(None);
                        };
                        let mut corregido = plano(quitar_sobrantes(leido.into_owned(), abiertos));
                        corregido.compress().map_err(|_| DEMASIADO_GRANDE)?;
                        let corregido = crear(documento, corregido)?;
                        self.corregidos.insert((id, abiertos), corregido);
                        corregido
                    }
                };
                corregidos.push(corregido.into());
            }
            abiertos += pila.neto + sobran;
        }
        Ok(Some((corregidos, abiertos)))
    }
}

fn plano(contenido: Vec<u8>) -> Stream {
    Stream::new(Dictionary::new(), contenido)
}

// `add_object` de lopdf entra en pánico cuando un PDF ya gastó los números de objeto.
pub fn crear(documento: &mut Document, objeto: impl Into<Object>) -> Resultado<ObjectId> {
    documento
        .try_add_object(objeto)
        .map_err(|_| DEMASIADO_GRANDE)
}

/// Copia un diccionario que puede faltar; si hay otra cosa en su lugar, es como si faltara.
pub fn copia_de(documento: &Document, valor: Option<&Object>) -> Dictionary {
    valor
        .and_then(|valor| resolver(documento, valor).as_dict().ok())
        .cloned()
        .unwrap_or_default()
}

/// Agrega los objetos a una clase de recursos y devuelve los nombres libres que les tocaron.
pub fn agregar_recursos(
    documento: &Document,
    recursos: &mut Dictionary,
    clase: &str,
    base: &str,
    objetos: impl IntoIterator<Item = Object>,
) -> Vec<Vec<u8>> {
    let mut grupo = copia_de(documento, recursos.get(clase.as_bytes()).ok());
    let mut intento = 0;
    let mut nombre = base.as_bytes().to_vec();
    let mut nombres = Vec::new();
    for objeto in objetos {
        while grupo.has(&nombre) {
            intento += 1;
            nombre = format!("{base}{intento}").into_bytes();
        }
        grupo.set(nombre.clone(), objeto);
        nombres.push(nombre.clone());
    }
    if !nombres.is_empty() {
        recursos.set(clase, grupo);
    }
    nombres
}

fn originales(documento: &Document, pagina: ObjectId) -> Resultado<Vec<Object>> {
    let pagina = documento
        .get_dictionary(pagina)
        .map_err(|_| SIN_ESA_PAGINA)?;
    match pagina.get(b"Contents") {
        Ok(Object::Array(lista)) => Ok(lista.clone()),
        // La referencia puede ser a un flujo o a un objeto que guarda la lista.
        Ok(referencia @ Object::Reference(_)) => Ok(match resolver(documento, referencia) {
            Object::Array(lista) => lista.clone(),
            _ => vec![referencia.clone()],
        }),
        _ => Ok(Vec::new()),
    }
}

/// Sigue los `q` y `Q` que son operadores; `None` si acaba a medio texto o a media imagen.
fn pila_en(contenido: &[u8]) -> Option<Pila> {
    let mut pila = Pila::default();
    let mut trozos = Trozos::de(contenido);
    for trozo in &mut trozos {
        match &contenido[trozo] {
            b"q" => pila.neto += 1,
            b"Q" => pila.neto -= 1,
            _ => {}
        }
        pila.minimo = pila.minimo.min(pila.neto);
    }
    (!trozos.a_medias).then_some(pila)
}

fn quitar_sobrantes(mut contenido: Vec<u8>, mut abiertos: i64) -> Vec<u8> {
    let mut sobrantes = Vec::new();
    for trozo in Trozos::de(&contenido) {
        match &contenido[trozo.clone()] {
            b"q" => abiertos += 1,
            b"Q" if abiertos == 0 => sobrantes.push(trozo.start),
            b"Q" => abiertos -= 1,
            _ => {}
        }
    }
    for sobrante in sobrantes {
        contenido[sobrante] = b' ';
    }
    contenido
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use lopdf::dictionary;

    fn pila(contenido: &[u8]) -> Option<(i64, i64)> {
        pila_en(contenido).map(|pila| (pila.minimo, pila.neto))
    }

    #[test]
    fn cuenta_solo_los_q_que_son_operadores() {
        let casos: [(&[u8], (i64, i64)); 17] = [
            (b"", (0, 0)),
            (b"q 1 0 0 1 0 0 cm Q", (0, 0)),
            (b"Q", (-1, -1)),
            (b"q", (0, 1)),
            (b"q q Q Q Q Q q", (-2, -1)),
            (b"[(a)]TJ Q[]0 d q", (-1, 0)),
            (b"(Q \\) Q (Q) Q) Tj", (0, 0)),
            (b"/Q gs /q Do /Q#20Q gs", (0, 0)),
            (b"<51> Tj << /Q /Q >> BDC q", (0, 1)),
            (b"% Q Q Q\nq % q", (0, 1)),
            (b"qQ Qq q1 1Q QBT", (0, 0)),
            (b"BI /W 1 /H 1 ID Q Q \xff EI Q", (-1, -1)),
            (b"BI /W 1 ID EI \xff\xfe Q EI\xff EI\nq", (0, 1)),
            (b"BI /F /A85 /W 1 ID EI q q EI q~>\nEI q", (0, 1)),
            (b"BI ID x EI BI ID Q EI", (0, 0)),
            (b"BI /W 7 /H 1 /BPC 8 /CS /G ID EI Q Q EI Q", (-1, -1)),
            (b"q\nQ\rQ\tq\x0cq\0q", (-1, 2)),
        ];
        for (contenido, esperada) in casos {
            let escrito = String::from_utf8_lossy(contenido);
            assert_eq!(pila(contenido), Some(esperada), "{escrito}");
        }
    }

    #[test]
    fn lo_que_acaba_a_medias_no_se_cuenta() {
        for contenido in [
            b"q (sin cerrar".as_slice(),
            b"q (\\",
            b"q BI /W 1 ID \xff\xff",
            b"q BI /F /A85 ID abc EI Q",
        ] {
            assert_eq!(pila(contenido), None);
        }
    }

    /// Las matrices de escala con las que se dibuja lo último, como las sigue un visor.
    fn estado_al_final(contenidos: &[Vec<u8>]) -> Vec<String> {
        let (ultimo, antes) = contenidos.split_last().unwrap();
        assert_eq!(ultimo, b"SELLO");
        let texto = String::from_utf8(antes.join(&b' ')).unwrap();
        let (mut actual, mut pila) = (Vec::new(), Vec::new());
        for palabra in texto.split_whitespace() {
            match palabra {
                "q" => pila.push(actual.clone()),
                "Q" => actual = pila.pop().unwrap(),
                otra => actual.push(otra.to_string()),
            }
        }
        assert!(pila.is_empty());
        actual
    }

    fn sellada(contenidos: &[Stream]) -> Vec<Vec<u8>> {
        let mut documento = Document::with_version("1.7");
        let lista: Vec<Object> = contenidos
            .iter()
            .map(|flujo| documento.add_object(flujo.clone()).into())
            .collect();
        let pagina = documento.add_object(dictionary! { "Type" => "Page", "Contents" => lista });
        Agregador::default()
            .agregar(
                &mut documento,
                pagina,
                b"SELLO".to_vec(),
                Dictionary::new().into(),
            )
            .unwrap();
        let hoja = documento.get_dictionary(pagina).unwrap();
        let contenidos = hoja.get(b"Contents").unwrap().as_array().unwrap();
        contenidos
            .iter()
            .map(|id| {
                let flujo = documento.dereference(id).unwrap().1.as_stream().unwrap();
                completo(&documento, flujo).unwrap_or_default().into_owned()
            })
            .collect()
    }

    fn de_texto(contenido: &str) -> Stream {
        plano(contenido.as_bytes().to_vec())
    }

    #[test]
    fn lo_nuevo_se_dibuja_como_en_una_hoja_vacia() {
        let casos: [&[&str]; 7] = [
            &["escala"],
            &["escala Q mueve"],
            &["Q Q Q escala"],
            &["q escala q mueve"],
            &["Q q escala", "Q Q mueve q"],
            &["q", "escala", "Q", "Q", "mueve"],
            &[],
        ];
        for contenidos in casos {
            let flujos: Vec<Stream> = contenidos.iter().map(|c| de_texto(c)).collect();
            assert!(
                estado_al_final(&sellada(&flujos)).is_empty(),
                "{contenidos:?}"
            );
        }
    }

    #[test]
    fn un_contenido_ilegible_se_encierra_con_un_solo_par() {
        let raro = Stream::new(dictionary! { "Filter" => "Raro" }, b"??".to_vec());
        let flujos = sellada(&[de_texto("Q Q"), raro]);
        assert_eq!(flujos[0], b"q\n");
        assert_eq!(flujos[3], b"\nQ\n");
    }

    #[test]
    fn los_q_que_sobran_se_vuelven_espacios_y_lo_demas_no_se_toca() {
        let mut segundo = de_texto("Q (Q) Tj Q mueve");
        segundo.dict.set("Filter", "ASCIIHexDecode");
        let letras = segundo.content.iter().map(|byte| format!("{byte:02x}"));
        segundo.content = (letras.collect::<String>() + ">").into_bytes();
        let flujos = sellada(&[de_texto("q escala"), segundo.clone(), segundo]);
        let esperados = [
            "q\n",
            "q escala",
            "Q (Q) Tj   mueve",
            "  (Q) Tj   mueve",
            "\nQ\n",
            "SELLO",
        ];
        assert_eq!(flujos, esperados.map(|texto| texto.as_bytes().to_vec()));
    }

    #[test]
    fn un_contenido_se_corrige_una_sola_vez_por_como_llega_la_pila() {
        let mut documento = Document::with_version("1.7");
        let comun = documento.add_object(de_texto("Q Q escala"));
        let abre = documento.add_object(de_texto("q"));
        let mut agregador = Agregador::default();
        let mut segundos = Vec::new();
        for lista in [vec![comun], vec![comun], vec![abre, comun]] {
            let lista: Vec<Object> = lista.into_iter().map(Object::from).collect();
            let pagina = documento.add_object(dictionary! { "Contents" => lista });
            agregador
                .agregar(&mut documento, pagina, Vec::new(), Object::Null)
                .unwrap();
            let hoja = documento.get_dictionary(pagina).unwrap();
            let contenidos = hoja.get(b"Contents").unwrap().as_array().unwrap();
            segundos.push(contenidos[contenidos.len() - 3].as_reference().unwrap());
        }
        assert_eq!(segundos[0], segundos[1]);
        assert_ne!(segundos[0], segundos[2]);
        let original = documento.get_object(comun).unwrap().as_stream().unwrap();
        assert_eq!(original.content, b"Q Q escala");
    }

    #[test]
    fn un_contenido_repetido_sin_fin_no_pide_memoria_sin_fin() {
        let mut documento = Document::with_version("1.7");
        let flujo = documento.add_object(de_texto(&"q ".repeat(1 << 11)));
        let lista = vec![Object::from(flujo); 1 << 10];
        let pagina = documento.add_object(dictionary! { "Contents" => lista });
        let resultado =
            Agregador::default().agregar(&mut documento, pagina, Vec::new(), Object::Null);
        assert_eq!(resultado, Err(DEMASIADO_GRANDE));
    }

    #[test]
    fn los_nombres_que_choquen_se_numeran() {
        let documento = Document::with_version("1.7");
        let mut recursos = dictionary! { "Font" => dictionary! { "A" => 1, "A2" => 2 } };
        let objetos = [7, 8, 9].map(Object::from);
        let nombres = agregar_recursos(&documento, &mut recursos, "Font", "A", objetos);
        assert_eq!(nombres, [b"A1".to_vec(), b"A3".to_vec(), b"A4".to_vec()]);
        assert_eq!(recursos.get(b"Font").unwrap().as_dict().unwrap().len(), 5);
    }
}
