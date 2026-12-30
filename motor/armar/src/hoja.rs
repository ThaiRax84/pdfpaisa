use crate::errores::{DEMASIADO_GRANDE, NO_ES_PDF, Resultado, SIN_ESA_PAGINA};
use crate::lectura::{completo, contiene, par, resolver};
use lopdf::{Dictionary, Document, Error, Object, ObjectId, Stream};
use std::collections::{BTreeMap, HashMap};

const ESPACIOS: &[u8] = b"\0\t\n\x0c\r ";
const DELIMITADORES: &[u8] = b"()<>[]{}/%";
// Lo que se mira después de un `EI` para saber si ahí sigue texto o todavía es imagen.
const TRAS_LA_IMAGEN: usize = 10;
// Un contenido repetido en la lista multiplica los suyos: sin tope, unos bytes pedirían gigas.
const TOPE_DE_PARES: i64 = 1 << 20;

/// Lo que unos contenidos hacen con la pila de estados que manejan `q` y `Q`.
#[derive(Clone, Copy, Default)]
struct Pila {
    /// Hasta dónde baja: cada `Q` sin su `q` resta uno.
    minimo: i64,
    /// Cómo queda al final.
    neto: i64,
}

impl Pila {
    fn sumar(&mut self, otra: Self) {
        self.minimo = self.minimo.min(self.neto + otra.minimo);
        self.neto += otra.neto;
    }
}

/// El único lugar que agrega contenido a una hoja.
#[derive(Default)]
pub struct Agregador {
    pilas: HashMap<ObjectId, Option<Pila>>,
    abren: BTreeMap<usize, ObjectId>,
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
        let pila = self.pila_de(documento, &originales).unwrap_or_default();
        let abiertos = pares(1 - pila.minimo)?;
        let por_cerrar = pares(1 - pila.minimo + pila.neto)?;
        let abre = compartido(documento, &mut self.abren, abiertos, |n| b"q\n".repeat(n))?;
        let cierra = compartido(documento, &mut self.cierran, por_cerrar, |n| {
            [b"\n".as_slice(), &b"Q\n".repeat(n)].concat()
        })?;
        let dibujo = crear(documento, Stream::new(Dictionary::new(), dibujo))?;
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

    /// `None` si algún contenido no se puede leer.
    fn pila_de(&mut self, documento: &Document, contenidos: &[Object]) -> Option<Pila> {
        let mut pila = Pila::default();
        for contenido in contenidos {
            let Ok((Some(id), Object::Stream(flujo))) = documento.dereference(contenido) else {
                continue;
            };
            // Muchas hojas pueden compartir un contenido enorme: cada uno se lee una vez.
            let suya = self
                .pilas
                .entry(id)
                .or_insert_with(|| pila_en(&completo(documento, flujo)?));
            pila.sumar((*suya)?);
        }
        Some(pila)
    }
}

fn pares(cuantos: i64) -> Resultado<usize> {
    if cuantos > TOPE_DE_PARES {
        return Err(DEMASIADO_GRANDE);
    }
    usize::try_from(cuantos).map_err(|_| DEMASIADO_GRANDE)
}

fn compartido(
    documento: &mut Document,
    hechos: &mut BTreeMap<usize, ObjectId>,
    cuantos: usize,
    contenido: impl FnOnce(usize) -> Vec<u8>,
) -> Resultado<ObjectId> {
    if let Some(&hecho) = hechos.get(&cuantos) {
        return Ok(hecho);
    }
    let nuevo = crear(
        documento,
        Stream::new(Dictionary::new(), contenido(cuantos)),
    )?;
    hechos.insert(cuantos, nuevo);
    Ok(nuevo)
}

// `add_object` de lopdf entra en pánico cuando un PDF ya gastó los números de objeto.
pub fn crear(documento: &mut Document, objeto: impl Into<Object>) -> Resultado<ObjectId> {
    documento
        .try_add_object(objeto)
        .map_err(|_| DEMASIADO_GRANDE)
}

/// Copia un diccionario que puede faltar; si hay otra cosa en su lugar, el PDF está roto.
pub fn copia_de(documento: &Document, valor: Option<&Object>) -> Resultado<Dictionary> {
    let Some(valor) = valor else {
        return Ok(Dictionary::new());
    };
    match documento.dereference(valor) {
        Ok((_, Object::Dictionary(diccionario))) => Ok(diccionario.clone()),
        Ok((_, Object::Null)) | Err(Error::ObjectNotFound(_)) => Ok(Dictionary::new()),
        _ => Err(NO_ES_PDF),
    }
}

/// Agrega los objetos a una clase de recursos y devuelve los nombres libres que les tocaron.
pub fn agregar_recursos(
    documento: &Document,
    recursos: &mut Dictionary,
    clase: &str,
    base: &str,
    objetos: impl IntoIterator<Item = Object>,
) -> Resultado<Vec<Vec<u8>>> {
    let mut grupo = copia_de(documento, recursos.get(clase.as_bytes()).ok())?;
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
    Ok(nombres)
}

fn originales(documento: &Document, pagina: ObjectId) -> Resultado<Vec<Object>> {
    let pagina = documento
        .get_dictionary(pagina)
        .map_err(|_| SIN_ESA_PAGINA)?;
    match pagina.get(b"Contents") {
        Err(_) | Ok(Object::Null) => Ok(Vec::new()),
        Ok(Object::Array(lista)) => Ok(lista.clone()),
        // La referencia puede ser a un flujo o a un objeto que guarda la lista.
        Ok(referencia @ Object::Reference(_)) => Ok(match resolver(documento, referencia) {
            Object::Array(lista) => lista.clone(),
            _ => vec![referencia.clone()],
        }),
        Ok(_) => Err(NO_ES_PDF),
    }
}

/// Sigue los `q` y `Q` que son operadores; `None` si acaba a medio texto o a media imagen.
fn pila_en(contenido: &[u8]) -> Option<Pila> {
    let mut pila = Pila::default();
    let mut resto = contenido;
    let mut imagen = resto;
    while let Some((&byte, cola)) = resto.split_first() {
        resto = match byte {
            b'%' => desde_el(cola, |byte| matches!(byte, b'\n' | b'\r')),
            b'(' => tras_texto(cola)?,
            b'<' if !cola.starts_with(b"<") => desde_el(cola, |byte| byte == b'>'),
            b'<' => &cola[1..],
            b'/' => desde_el(cola, |byte| !es_regular(byte)),
            _ if !es_regular(byte) => cola,
            _ => {
                let cola = desde_el(resto, |byte| !es_regular(byte));
                match &resto[..resto.len() - cola.len()] {
                    b"q" => pila.sumar(Pila { minimo: 0, neto: 1 }),
                    b"Q" => pila.sumar(Pila {
                        minimo: -1,
                        neto: -1,
                    }),
                    b"BI" => imagen = cola,
                    b"ID" => {
                        let descripcion = &imagen[..imagen.len() - resto.len()];
                        resto = tras_imagen(descripcion, cola)?;
                        continue;
                    }
                    _ => {}
                }
                cola
            }
        };
    }
    Some(pila)
}

fn es_regular(byte: u8) -> bool {
    !ESPACIOS.contains(&byte) && !DELIMITADORES.contains(&byte)
}

fn desde_el(datos: &[u8], es: impl Fn(u8) -> bool) -> &[u8] {
    let fin = datos.iter().position(|&byte| es(byte));
    &datos[fin.unwrap_or(datos.len())..]
}

/// Lo que sigue al paréntesis que cierra un texto; adentro puede haber pares y escapes.
fn tras_texto(datos: &[u8]) -> Option<&[u8]> {
    let mut abiertos = 1_usize;
    let mut bytes = datos.iter();
    while abiertos > 0 {
        match bytes.next()? {
            b'\\' => {
                bytes.next()?;
            }
            b'(' => abiertos += 1,
            b')' => abiertos -= 1,
            _ => {}
        }
    }
    Some(bytes.as_slice())
}

/// Lo que sigue al `EI` que cierra una imagen incrustada.
fn tras_imagen<'a>(descripcion: &[u8], datos: &'a [u8]) -> Option<&'a [u8]> {
    // Solo ASCII85 puede escribir `EI` entre texto; termina con `~>`.
    let en_letras = contiene(descripcion, b"/A85") || contiene(descripcion, b"/ASCII85Decode");
    let mut desde = if en_letras {
        par(datos, 0, |a, b| (a == b'~') & (b == b'>'))?
    } else {
        0
    };
    loop {
        let fin = par(datos, desde, |a, b| (a == b'E') & (b == b'I'))?;
        let cola = &datos[fin + 2..];
        if sigue_texto(cola) {
            return Some(cola);
        }
        desde = fin + 1;
    }
}

/// Entre los bytes de la imagen puede haber un `EI` por azar, pero no seguido de texto.
fn sigue_texto(cola: &[u8]) -> bool {
    let espacio = |byte: &u8| matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ');
    cola.first().is_none_or(espacio)
        && cola
            .iter()
            .take(TRAS_LA_IMAGEN)
            .all(|byte| espacio(byte) || byte.is_ascii_graphic())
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
        let casos: [(&[u8], (i64, i64)); 16] = [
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
                "Q" => actual = pila.pop().unwrap_or(actual),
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
                flujo.content.clone()
            })
            .collect()
    }

    fn plano(contenido: &str) -> Stream {
        Stream::new(Dictionary::new(), contenido.as_bytes().to_vec())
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
            let flujos: Vec<Stream> = contenidos.iter().map(|c| plano(c)).collect();
            assert!(
                estado_al_final(&sellada(&flujos)).is_empty(),
                "{contenidos:?}"
            );
        }
    }

    #[test]
    fn un_contenido_ilegible_se_encierra_con_un_solo_par() {
        let raro = Stream::new(dictionary! { "Filter" => "Raro" }, b"??".to_vec());
        let flujos = sellada(&[plano("Q Q"), raro]);
        assert_eq!(flujos[0], b"q\n");
        assert_eq!(flujos[3], b"\nQ\n");
    }

    #[test]
    fn un_contenido_repetido_sin_fin_no_pide_memoria_sin_fin() {
        let mut documento = Document::with_version("1.7");
        let flujo = documento.add_object(plano(&"Q ".repeat(1 << 11)));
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
        let nombres = agregar_recursos(&documento, &mut recursos, "Font", "A", objetos).unwrap();
        assert_eq!(nombres, [b"A1".to_vec(), b"A3".to_vec(), b"A4".to_vec()]);
        assert_eq!(recursos.get(b"Font").unwrap().as_dict().unwrap().len(), 5);
    }
}
