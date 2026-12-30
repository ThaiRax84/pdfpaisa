use crate::errores::{DEMASIADO_GRANDE, NO_ES_PDF, Resultado, SIN_ESA_PAGINA, TEXTO_IMPOSIBLE};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Error, Object, ObjectId, Stream, StringFormat, dictionary};
use std::collections::BTreeMap;

const MARGEN: f64 = 28.0;
const GRIS_OSCURO: f64 = 0.25;
const GRIS_MEDIO: f64 = 0.5;
const CARTA: [f64; 4] = [0.0, 0.0, 612.0, 792.0];
const TOPE_DE_PADRES: usize = 256;

// Medidas verticales de Helvetica, en veces el tamaño de la letra.
const MAYUSCULA: f64 = 0.718;
const BAJO_LINEA: f64 = 0.225;

// Anchos de Helvetica (AFM de Adobe) en milésimas del tamaño, desde el código 32 de WinAnsi.
const ANCHOS: [u16; 224] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
    0, 556, 0, 222, 556, 333, 1000, 556, 556, 333, 1000, 667, 333, 1000, 0, 611, 0, 0, 222, 222,
    333, 333, 350, 556, 1000, 333, 1000, 500, 333, 944, 0, 500, 667, 278, 333, 556, 556, 556, 556,
    260, 556, 333, 737, 370, 556, 584, 333, 737, 333, 400, 584, 333, 333, 333, 556, 537, 278, 333,
    333, 365, 556, 834, 834, 834, 611, 667, 667, 667, 667, 667, 667, 1000, 722, 667, 667, 667, 667,
    278, 278, 278, 278, 722, 722, 778, 778, 778, 778, 778, 584, 778, 722, 722, 722, 722, 667, 667,
    611, 556, 556, 556, 556, 556, 556, 889, 500, 556, 556, 556, 556, 278, 278, 278, 278, 556, 556,
    556, 556, 556, 556, 556, 584, 611, 556, 556, 556, 556, 500, 556, 500,
];

pub enum Vertical {
    Arriba,
    Abajo,
}

pub enum Horizontal {
    Izquierda,
    Centro,
    Derecha,
}

pub enum Formato {
    Numero,
    NumeroDeTotal,
    PaginaNumeroDeTotal,
}

pub struct Numeracion {
    pub vertical: Vertical,
    pub horizontal: Horizontal,
    pub formato: Formato,
    pub inicio: u32,
    pub tamano: f32,
}

pub struct Marca {
    pub texto: String,
    pub tamano: f32,
    pub opacidad: f32,
}

pub fn numerar(
    documento: &mut Document,
    paginas: &[ObjectId],
    numeracion: &Numeracion,
) -> Resultado<()> {
    if !(6.0..=72.0).contains(&numeracion.tamano) {
        return Err(DEMASIADO_GRANDE);
    }
    let tamano = f64::from(numeracion.tamano);
    let total = (u64::from(numeracion.inicio) + paginas.len() as u64).saturating_sub(1);
    let mut sellador = Sellador::nuevo(documento, None)?;
    for (numero, &pagina) in (u64::from(numeracion.inicio)..).zip(paginas) {
        let hoja = Hoja::de(documento, pagina)?;
        let texto = a_winansi(&rotulo(&numeracion.formato, numero, total))?;
        let (x, y) = lugar(numeracion, &hoja, ancho_de(&texto) * tamano);
        let trazo = Trazo {
            texto,
            tamano,
            gris: GRIS_OSCURO,
            matriz: [1.0, 0.0, 0.0, 1.0, x, y],
        };
        sellador.estampar(documento, pagina, &hoja, trazo)?;
    }
    Ok(())
}

pub fn marcar(documento: &mut Document, paginas: &[ObjectId], marca: &Marca) -> Resultado<()> {
    if !(6.0..=300.0).contains(&marca.tamano) || !(0.05..=1.0).contains(&marca.opacidad) {
        return Err(DEMASIADO_GRANDE);
    }
    if marca.texto.is_empty() {
        return Err(TEXTO_IMPOSIBLE);
    }
    let texto = a_winansi(&marca.texto)?;
    let mut sellador = Sellador::nuevo(documento, Some(marca.opacidad))?;
    for &pagina in paginas {
        let hoja = Hoja::de(documento, pagina)?;
        let trazo = en_diagonal(texto.clone(), f64::from(marca.tamano), &hoja);
        sellador.estampar(documento, pagina, &hoja, trazo)?;
    }
    Ok(())
}

/// La hoja como la ve la persona: origen abajo a la izquierda y medidas en puntos.
struct Hoja {
    ancho: f64,
    alto: f64,
    /// Matriz que lleva la hoja vista a las unidades del PDF.
    a_pdf: [f64; 6],
}

impl Hoja {
    fn de(documento: &Document, pagina: ObjectId) -> Resultado<Self> {
        let pagina = documento
            .get_dictionary(pagina)
            .map_err(|_| SIN_ESA_PAGINA)?;
        let medios = caja(documento, heredado(documento, pagina, b"MediaBox")).unwrap_or(CARTA);
        let [izquierda, abajo, derecha, arriba] =
            caja(documento, heredado(documento, pagina, b"CropBox"))
                .and_then(|recorte| cruce(recorte, medios))
                .unwrap_or(medios);
        let unidad = pagina
            .get(b"UserUnit")
            .ok()
            .and_then(|valor| numero(documento, valor))
            .filter(|&unidad| unidad > 0.0)
            .unwrap_or(1.0);
        let giro = heredado(documento, pagina, b"Rotate")
            .and_then(|valor| numero(documento, valor))
            .unwrap_or(0.0);
        let (ancho, alto) = ((derecha - izquierda) * unidad, (arriba - abajo) * unidad);
        let punto = unidad.recip();
        let (ancho, alto, a_pdf) = match (giro as i64).rem_euclid(360) {
            90 => (alto, ancho, [0.0, punto, -punto, 0.0, derecha, abajo]),
            180 => (ancho, alto, [-punto, 0.0, 0.0, -punto, derecha, arriba]),
            270 => (alto, ancho, [0.0, -punto, punto, 0.0, izquierda, arriba]),
            _ => (ancho, alto, [punto, 0.0, 0.0, punto, izquierda, abajo]),
        };
        Ok(Self { ancho, alto, a_pdf })
    }
}

fn heredado<'a>(
    documento: &'a Document,
    pagina: &'a Dictionary,
    clave: &[u8],
) -> Option<&'a Object> {
    let mut nodo = pagina;
    for _ in 0..TOPE_DE_PADRES {
        if let Ok(valor) = nodo.get(clave) {
            return Some(valor);
        }
        nodo = nodo
            .get_deref(b"Parent", documento)
            .and_then(Object::as_dict)
            .ok()?;
    }
    None
}

fn numero(documento: &Document, valor: &Object) -> Option<f64> {
    let (_, valor) = documento.dereference(valor).ok()?;
    valor
        .as_float_f64()
        .ok()
        .filter(|numero| numero.is_finite())
}

/// `[izquierda, abajo, derecha, arriba]`, solo si es un rectángulo con área.
fn caja(documento: &Document, valor: Option<&Object>) -> Option<[f64; 4]> {
    let (_, valor) = documento.dereference(valor?).ok()?;
    let lados = valor
        .as_array()
        .ok()?
        .iter()
        .map(|lado| numero(documento, lado))
        .collect::<Option<Vec<f64>>>()?;
    let &[x1, y1, x2, y2] = lados.as_slice() else {
        return None;
    };
    con_area([x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2)])
}

fn cruce(una: [f64; 4], otra: [f64; 4]) -> Option<[f64; 4]> {
    con_area([
        una[0].max(otra[0]),
        una[1].max(otra[1]),
        una[2].min(otra[2]),
        una[3].min(otra[3]),
    ])
}

fn con_area(caja: [f64; 4]) -> Option<[f64; 4]> {
    (caja[2] > caja[0] && caja[3] > caja[1]).then_some(caja)
}

fn rotulo(formato: &Formato, numero: u64, total: u64) -> String {
    match formato {
        Formato::Numero => numero.to_string(),
        Formato::NumeroDeTotal => format!("{numero} de {total}"),
        Formato::PaginaNumeroDeTotal => format!("Página {numero} de {total}"),
    }
}

fn lugar(numeracion: &Numeracion, hoja: &Hoja, largo: f64) -> (f64, f64) {
    let x = match numeracion.horizontal {
        Horizontal::Izquierda => MARGEN,
        Horizontal::Centro => (hoja.ancho - largo) / 2.0,
        Horizontal::Derecha => hoja.ancho - MARGEN - largo,
    };
    let y = match numeracion.vertical {
        Vertical::Arriba => hoja.alto - MARGEN - MAYUSCULA * f64::from(numeracion.tamano),
        Vertical::Abajo => MARGEN,
    };
    (x, y)
}

/// Una línea de texto ya colocada sobre la hoja vista.
struct Trazo {
    texto: Vec<u8>,
    tamano: f64,
    gris: f64,
    /// Dónde empieza la línea y hacia dónde corre.
    matriz: [f64; 6],
}

fn en_diagonal(texto: Vec<u8>, pedido: f64, hoja: &Hoja) -> Trazo {
    let diagonal = hoja.ancho.hypot(hoja.alto);
    let (coseno, seno) = (hoja.ancho / diagonal, hoja.alto / diagonal);
    // La caja de la línea, simétrica respecto a media mayúscula, debe caber ya inclinada.
    let largo = ancho_de(&texto);
    let grueso = MAYUSCULA + 2.0 * BAJO_LINEA;
    let cabe = (hoja.ancho / (largo * coseno + grueso * seno))
        .min(hoja.alto / (largo * seno + grueso * coseno));
    let tamano = pedido.min(cabe);
    let (medio_largo, media_mayuscula) = (largo * tamano / 2.0, MAYUSCULA * tamano / 2.0);
    let x = hoja.ancho / 2.0 - coseno * medio_largo + seno * media_mayuscula;
    let y = hoja.alto / 2.0 - seno * medio_largo - coseno * media_mayuscula;
    Trazo {
        texto,
        tamano,
        gris: GRIS_MEDIO,
        matriz: [coseno, seno, -seno, coseno, x, y],
    }
}

/// El largo de la línea con letra de un punto.
fn ancho_de(texto: &[u8]) -> f64 {
    let milesimas = texto
        .iter()
        .map(|&byte| f64::from(ANCHOS[usize::from(byte) - 32]));
    milesimas.sum::<f64>() / 1000.0
}

fn a_winansi(texto: &str) -> Resultado<Vec<u8>> {
    texto.chars().map(byte_winansi).collect()
}

fn byte_winansi(letra: char) -> Resultado<u8> {
    // Fuera del tramo 0x80-0x9F, WinAnsi usa los mismos números que Unicode.
    Ok(match letra {
        ' '..='~' | '\u{a0}'..='\u{ff}' => letra as u8,
        '€' => 0x80,
        '‚' => 0x82,
        'ƒ' => 0x83,
        '„' => 0x84,
        '…' => 0x85,
        '†' => 0x86,
        '‡' => 0x87,
        'ˆ' => 0x88,
        '‰' => 0x89,
        'Š' => 0x8a,
        '‹' => 0x8b,
        'Œ' => 0x8c,
        'Ž' => 0x8e,
        '‘' => 0x91,
        '’' => 0x92,
        '“' => 0x93,
        '”' => 0x94,
        '•' => 0x95,
        '–' => 0x96,
        '—' => 0x97,
        '˜' => 0x98,
        '™' => 0x99,
        'š' => 0x9a,
        '›' => 0x9b,
        'œ' => 0x9c,
        'ž' => 0x9e,
        'Ÿ' => 0x9f,
        _ => return Err(TEXTO_IMPOSIBLE),
    })
}

/// Con qué nombres quedaron la letra y la transparencia en los recursos de una hoja.
#[derive(Clone)]
struct Nombres {
    letra: Vec<u8>,
    transparencia: Option<Vec<u8>>,
}

/// Los objetos que todas las hojas de una pasada usan en común.
struct Sellador {
    abre: ObjectId,
    cierra: ObjectId,
    letra: ObjectId,
    transparencia: Option<ObjectId>,
    // Los recursos que comparten cientos de hojas se copian una sola vez: una copia por hoja
    // agotaría la memoria.
    copiados: BTreeMap<ObjectId, (ObjectId, Nombres)>,
}

impl Sellador {
    fn nuevo(documento: &mut Document, opacidad: Option<f32>) -> Resultado<Self> {
        let letra = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        };
        let transparencia = opacidad.map(|opacidad| {
            let estado = dictionary! { "Type" => "ExtGState", "ca" => opacidad, "CA" => opacidad };
            crear(documento, estado)
        });
        Ok(Self {
            transparencia: transparencia.transpose()?,
            abre: crear(documento, Stream::new(Dictionary::new(), b"q\n".to_vec()))?,
            cierra: crear(documento, Stream::new(Dictionary::new(), b"\nQ\n".to_vec()))?,
            letra: crear(documento, letra)?,
            copiados: BTreeMap::new(),
        })
    }

    fn estampar(
        &mut self,
        documento: &mut Document,
        pagina: ObjectId,
        hoja: &Hoja,
        trazo: Trazo,
    ) -> Resultado<()> {
        let (recursos, nombres) = self.recursos_para(documento, pagina)?;
        let dibujo = dibujar(hoja, trazo, nombres)?;
        let sello = crear(documento, Stream::new(Dictionary::new(), dibujo))?;
        let mut contenidos = vec![Object::Reference(self.abre)];
        contenidos.extend(originales(documento, pagina)?);
        contenidos.extend([self.cierra.into(), sello.into()]);
        let pagina = documento
            .get_dictionary_mut(pagina)
            .map_err(|_| SIN_ESA_PAGINA)?;
        pagina.set("Contents", contenidos);
        pagina.set("Resources", recursos);
        Ok(())
    }

    /// Una copia de los recursos de la hoja, con la letra y la transparencia agregadas.
    fn recursos_para(
        &mut self,
        documento: &mut Document,
        pagina: ObjectId,
    ) -> Resultado<(Object, Nombres)> {
        let pagina = documento
            .get_dictionary(pagina)
            .map_err(|_| SIN_ESA_PAGINA)?;
        let actuales = heredado(documento, pagina, b"Resources").cloned();
        let compartidos = actuales
            .as_ref()
            .and_then(|actuales| actuales.as_reference().ok());
        if let Some((copia, nombres)) = compartidos.and_then(|id| self.copiados.get(&id)) {
            return Ok(((*copia).into(), nombres.clone()));
        }
        let mut recursos = copia_de(documento, actuales.as_ref())?;
        let nombres = Nombres {
            letra: agregar(documento, &mut recursos, "Font", "PaisaLetra", self.letra)?,
            transparencia: self
                .transparencia
                .map(|id| agregar(documento, &mut recursos, "ExtGState", "PaisaVelo", id))
                .transpose()?,
        };
        let Some(compartidos) = compartidos else {
            return Ok((recursos.into(), nombres));
        };
        let copia = crear(documento, recursos)?;
        self.copiados.insert(compartidos, (copia, nombres.clone()));
        Ok((copia.into(), nombres))
    }
}

// `add_object` de lopdf entra en pánico cuando un PDF ya gastó los números de objeto.
fn crear(documento: &mut Document, objeto: impl Into<Object>) -> Resultado<ObjectId> {
    documento
        .try_add_object(objeto)
        .map_err(|_| DEMASIADO_GRANDE)
}

/// Copia un diccionario que puede faltar; si hay otra cosa en su lugar, el PDF está roto.
fn copia_de(documento: &Document, valor: Option<&Object>) -> Resultado<Dictionary> {
    let Some(valor) = valor else {
        return Ok(Dictionary::new());
    };
    match documento.dereference(valor) {
        Ok((_, Object::Dictionary(diccionario))) => Ok(diccionario.clone()),
        Ok((_, Object::Null)) | Err(Error::ObjectNotFound(_)) => Ok(Dictionary::new()),
        _ => Err(NO_ES_PDF),
    }
}

/// Agrega el objeto a una clase de recursos y devuelve el nombre libre que le tocó.
fn agregar(
    documento: &Document,
    recursos: &mut Dictionary,
    clase: &str,
    base: &str,
    objeto: ObjectId,
) -> Resultado<Vec<u8>> {
    let mut grupo = copia_de(documento, recursos.get(clase.as_bytes()).ok())?;
    let mut nombre = base.as_bytes().to_vec();
    let mut intento = 0;
    while grupo.has(&nombre) {
        intento += 1;
        nombre = format!("{base}{intento}").into_bytes();
    }
    grupo.set(nombre.clone(), objeto);
    recursos.set(clase, grupo);
    Ok(nombre)
}

fn originales(documento: &Document, pagina: ObjectId) -> Resultado<Vec<Object>> {
    let pagina = documento
        .get_dictionary(pagina)
        .map_err(|_| SIN_ESA_PAGINA)?;
    match pagina.get(b"Contents") {
        Err(_) | Ok(Object::Null) => Ok(Vec::new()),
        Ok(Object::Array(lista)) => Ok(lista.clone()),
        // La referencia puede ser a un flujo o a un objeto que guarda la lista.
        Ok(&Object::Reference(id)) => Ok(match documento.get_object(id) {
            Ok(Object::Array(lista)) => lista.clone(),
            _ => vec![id.into()],
        }),
        Ok(_) => Err(NO_ES_PDF),
    }
}

fn dibujar(hoja: &Hoja, trazo: Trazo, nombres: Nombres) -> Resultado<Vec<u8>> {
    let mut operaciones = vec![
        Operation::new("q", Vec::new()),
        Operation::new("cm", hoja.a_pdf.map(Object::from).to_vec()),
    ];
    if let Some(nombre) = nombres.transparencia {
        operaciones.push(Operation::new("gs", vec![Object::Name(nombre)]));
    }
    let texto = Object::String(trazo.texto, StringFormat::Hexadecimal);
    operaciones.extend([
        Operation::new("BT", Vec::new()),
        Operation::new("Tf", vec![Object::Name(nombres.letra), trazo.tamano.into()]),
        Operation::new("g", vec![trazo.gris.into()]),
        Operation::new("Tm", trazo.matriz.map(Object::from).to_vec()),
        Operation::new("Tj", vec![texto]),
        Operation::new("ET", Vec::new()),
        Operation::new("Q", Vec::new()),
    ]);
    let contenido = Content {
        operations: operaciones,
    };
    contenido.encode().map_err(|_| NO_ES_PDF)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const RECORTE: [f64; 4] = [30.0, 100.0, 430.0, 700.0];

    fn rectangulo(lados: [f64; 4]) -> Object {
        lados.map(Object::from).to_vec().into()
    }

    fn carta() -> Dictionary {
        dictionary! { "Type" => "Page", "MediaBox" => rectangulo(CARTA) }
    }

    fn recortada(giro: i64) -> Dictionary {
        let mut pagina = carta();
        pagina.set("MediaBox", rectangulo([-50.0, 40.0, 562.0, 832.0]));
        pagina.set("CropBox", rectangulo(RECORTE));
        pagina.set("Rotate", giro);
        pagina
    }

    fn documento_con(paginas: Vec<Dictionary>, raiz: Dictionary) -> (Document, Vec<ObjectId>) {
        let mut documento = Document::with_version("1.7");
        let padre = documento.new_object_id();
        let hojas: Vec<ObjectId> = paginas
            .into_iter()
            .map(|mut pagina| {
                pagina.set("Parent", padre);
                documento.add_object(pagina)
            })
            .collect();
        let mut arbol = raiz;
        arbol.set("Type", "Pages");
        arbol.set("Count", hojas.len() as i64);
        let hijas: Vec<Object> = hojas.iter().map(|&id| id.into()).collect();
        arbol.set("Kids", hijas);
        documento.set_object(padre, arbol);
        let catalogo = documento.add_object(dictionary! { "Type" => "Catalog", "Pages" => padre });
        documento.trailer.set("Root", catalogo);
        (documento, hojas)
    }

    fn una(pagina: Dictionary) -> (Document, Vec<ObjectId>) {
        documento_con(vec![pagina], Dictionary::new())
    }

    fn numeracion(vertical: Vertical, horizontal: Horizontal, formato: Formato) -> Numeracion {
        Numeracion {
            vertical,
            horizontal,
            formato,
            inicio: 1,
            tamano: 10.0,
        }
    }

    fn abajo_derecha() -> Numeracion {
        numeracion(Vertical::Abajo, Horizontal::Derecha, Formato::Numero)
    }

    fn marca(texto: &str, tamano: f32) -> Marca {
        Marca {
            texto: texto.to_string(),
            tamano,
            opacidad: 0.3,
        }
    }

    fn contenidos(documento: &Document, pagina: ObjectId) -> Vec<Vec<u8>> {
        let pagina = documento.get_dictionary(pagina).unwrap();
        let lista = pagina.get(b"Contents").unwrap().as_array().unwrap();
        lista
            .iter()
            .map(|flujo| {
                let id = flujo.as_reference().unwrap();
                let flujo = documento.get_object(id).unwrap().as_stream().unwrap();
                flujo.content.clone()
            })
            .collect()
    }

    fn operandos(documento: &Document, pagina: ObjectId, operador: &str) -> Vec<Object> {
        let sello = contenidos(documento, pagina).pop().unwrap();
        Content::decode(&sello)
            .unwrap()
            .operations
            .into_iter()
            .find(|operacion| operacion.operator == operador)
            .unwrap()
            .operands
    }

    fn numeros(documento: &Document, pagina: ObjectId, operador: &str) -> Vec<f64> {
        operandos(documento, pagina, operador)
            .iter()
            .map(|valor| valor.as_float_f64().unwrap())
            .collect()
    }

    fn texto(documento: &Document, pagina: ObjectId) -> Vec<u8> {
        let operandos = operandos(documento, pagina, "Tj");
        operandos[0].as_str().unwrap().to_vec()
    }

    fn tamano(documento: &Document, pagina: ObjectId) -> f64 {
        let operandos = operandos(documento, pagina, "Tf");
        operandos[1].as_float_f64().unwrap()
    }

    /// Dónde ve la persona un punto del PDF, escrito aparte de la matriz que se prueba.
    fn vista([x, y]: [f64; 2], giro: i64, unidad: f64) -> [f64; 2] {
        let [izquierda, abajo, derecha, arriba] = RECORTE;
        let punto = match giro {
            90 => [y - abajo, derecha - x],
            180 => [derecha - x, arriba - y],
            270 => [arriba - y, x - izquierda],
            _ => [x - izquierda, y - abajo],
        };
        punto.map(|medida| medida * unidad)
    }

    /// Principio de la línea de base en la hoja vista y un punto más adelante sobre ella.
    fn arranque(documento: &Document, pagina: ObjectId, giro: i64, unidad: f64) -> [[f64; 2]; 2] {
        let a_pdf = numeros(documento, pagina, "cm");
        let linea = numeros(documento, pagina, "Tm");
        let en_pdf = |x: f64, y: f64| {
            [
                a_pdf[0] * x + a_pdf[2] * y + a_pdf[4],
                a_pdf[1] * x + a_pdf[3] * y + a_pdf[5],
            ]
        };
        // El punto de adelante queda a un punto de papel: `unidad` veces menos en la hoja vista.
        [
            en_pdf(linea[4], linea[5]),
            en_pdf(linea[4] + linea[0], linea[5] + linea[1]),
        ]
        .map(|punto| vista(punto, giro, unidad))
    }

    fn cerca(obtenido: [f64; 2], esperado: [f64; 2]) {
        let lejos = (obtenido[0] - esperado[0]).abs() + (obtenido[1] - esperado[1]).abs();
        assert!(lejos < 1e-6, "{obtenido:?} en vez de {esperado:?}");
    }

    #[test]
    fn el_numero_queda_derecho_en_los_cuatro_giros_con_recorte_corrido() {
        for (giro, ancho) in [(0, 400.0), (90, 600.0), (180, 400.0), (270, 600.0)] {
            let (mut documento, hojas) = una(recortada(giro));
            numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
            let [inicio, delante] = arranque(&documento, hojas[0], giro, 1.0);
            let esperado = [ancho - 28.0 - 5.56, 28.0];
            cerca(inicio, esperado);
            cerca(delante, [esperado[0] + 1.0, esperado[1]]);
        }
    }

    #[test]
    fn las_seis_posiciones_respetan_el_margen() {
        let alta = 600.0 - 28.0 - 7.18;
        let casos = [
            (Vertical::Arriba, Horizontal::Izquierda, [28.0, alta]),
            (Vertical::Arriba, Horizontal::Centro, [197.22, alta]),
            (Vertical::Arriba, Horizontal::Derecha, [366.44, alta]),
            (Vertical::Abajo, Horizontal::Izquierda, [28.0, 28.0]),
            (Vertical::Abajo, Horizontal::Centro, [197.22, 28.0]),
            (Vertical::Abajo, Horizontal::Derecha, [366.44, 28.0]),
        ];
        for (vertical, horizontal, esperado) in casos {
            let (mut documento, hojas) = una(recortada(0));
            let pedido = numeracion(vertical, horizontal, Formato::Numero);
            numerar(&mut documento, &hojas, &pedido).unwrap();
            cerca(arranque(&documento, hojas[0], 0, 1.0)[0], esperado);
        }
    }

    #[test]
    fn user_unit_no_agranda_el_margen_ni_la_letra() {
        for giro in [0, 90, 180, 270] {
            let mut pagina = recortada(giro);
            pagina.set("UserUnit", 2);
            let (mut documento, hojas) = una(pagina);
            let pedido = numeracion(Vertical::Abajo, Horizontal::Izquierda, Formato::Numero);
            numerar(&mut documento, &hojas, &pedido).unwrap();
            let [inicio, delante] = arranque(&documento, hojas[0], giro, 2.0);
            cerca(inicio, [28.0, 28.0]);
            cerca(delante, [29.0, 28.0]);
            assert_eq!(tamano(&documento, hojas[0]), 10.0);
        }
    }

    #[test]
    fn pagina_n_de_m_cuenta_desde_el_inicio() {
        let (mut documento, hojas) = documento_con(vec![recortada(0); 18], Dictionary::new());
        let mut pedido = abajo_derecha();
        pedido.formato = Formato::PaginaNumeroDeTotal;
        pedido.inicio = 3;
        numerar(&mut documento, &hojas, &pedido).unwrap();
        assert_eq!(texto(&documento, hojas[0]), b"P\xe1gina 3 de 20");
        assert_eq!(texto(&documento, hojas[17]), b"P\xe1gina 20 de 20");
        // Los anchos de «Página 3 de 20» suman 6,727 milésimas.
        let inicio = arranque(&documento, hojas[0], 0, 1.0)[0];
        cerca(inicio, [400.0 - 28.0 - 67.27, 28.0]);
    }

    #[test]
    fn los_otros_formatos() {
        for (formato, esperado) in [(Formato::Numero, "1"), (Formato::NumeroDeTotal, "1 de 1")] {
            let (mut documento, hojas) = una(carta());
            let pedido = numeracion(Vertical::Abajo, Horizontal::Centro, formato);
            numerar(&mut documento, &hojas, &pedido).unwrap();
            assert_eq!(texto(&documento, hojas[0]), esperado.as_bytes());
            assert_eq!(numeros(&documento, hojas[0], "g"), [0.25]);
        }
    }

    #[test]
    fn acentos_y_signos_pasan_a_winansi() {
        let (mut documento, hojas) = una(carta());
        marcar(&mut documento, &hojas, &marca("ñandú ¿¡“sí”—€", 40.0)).unwrap();
        assert_eq!(
            texto(&documento, hojas[0]),
            b"\xf1and\xfa \xbf\xa1\x93s\xed\x94\x97\x80"
        );
    }

    #[test]
    fn lo_que_no_se_puede_escribir_da_menos_6() {
        for imposible in [
            "🙂",
            "",
            "dos\nrenglones",
            "con\tsalto",
            "\u{7f}",
            "\u{85}",
            "漢",
        ] {
            let (mut documento, hojas) = una(carta());
            let resultado = marcar(&mut documento, &hojas, &marca(imposible, 40.0));
            assert_eq!(resultado, Err(TEXTO_IMPOSIBLE), "{imposible:?}");
            assert!(!documento.get_dictionary(hojas[0]).unwrap().has(b"Contents"));
        }
    }

    #[test]
    fn las_medidas_fuera_de_rango_dan_menos_4() {
        let (mut documento, hojas) = una(carta());
        for (tamano, esperado) in [
            (5.9, Err(DEMASIADO_GRANDE)),
            (72.1, Err(DEMASIADO_GRANDE)),
            (f32::NAN, Err(DEMASIADO_GRANDE)),
            (6.0, Ok(())),
            (72.0, Ok(())),
        ] {
            let mut pedido = abajo_derecha();
            pedido.tamano = tamano;
            assert_eq!(numerar(&mut documento, &hojas, &pedido), esperado);
        }
        for (tamano, opacidad, esperado) in [
            (5.9, 0.5, Err(DEMASIADO_GRANDE)),
            (300.1, 0.5, Err(DEMASIADO_GRANDE)),
            (40.0, 0.04, Err(DEMASIADO_GRANDE)),
            (40.0, 1.01, Err(DEMASIADO_GRANDE)),
            (40.0, f32::NAN, Err(DEMASIADO_GRANDE)),
            (6.0, 0.05, Ok(())),
            (300.0, 1.0, Ok(())),
        ] {
            let mut pedido = marca("x", tamano);
            pedido.opacidad = opacidad;
            assert_eq!(marcar(&mut documento, &hojas, &pedido), esperado);
        }
    }

    /// Las cuatro esquinas de la caja de la marca en la hoja vista.
    fn esquinas(documento: &Document, pagina: ObjectId, giro: i64, largo: f64) -> [[f64; 2]; 4] {
        let [inicio, delante] = arranque(documento, pagina, giro, 1.0);
        let avance = [delante[0] - inicio[0], delante[1] - inicio[1]];
        let letra = tamano(documento, pagina);
        let punto = |a_lo_largo: f64, a_lo_alto: f64| {
            [
                inicio[0] + (avance[0] * a_lo_largo - avance[1] * a_lo_alto) * letra,
                inicio[1] + (avance[1] * a_lo_largo + avance[0] * a_lo_alto) * letra,
            ]
        };
        [
            punto(0.0, -0.225),
            punto(largo, -0.225),
            punto(0.0, 0.943),
            punto(largo, 0.943),
        ]
    }

    #[test]
    fn la_marca_va_centrada_sobre_la_diagonal() {
        for (giro, ancho, alto) in [(0, 400.0, 600.0), (90, 600.0, 400.0), (270, 600.0, 400.0)] {
            let (mut documento, hojas) = una(recortada(giro));
            marcar(&mut documento, &hojas, &marca("HOLA", 40.0)).unwrap();
            assert_eq!(tamano(&documento, hojas[0]), 40.0);
            assert_eq!(numeros(&documento, hojas[0], "g"), [0.5]);
            let [inicio, delante] = arranque(&documento, hojas[0], giro, 1.0);
            let diagonal = f64::hypot(ancho, alto);
            cerca(
                [delante[0] - inicio[0], delante[1] - inicio[1]],
                [ancho / diagonal, alto / diagonal],
            );
            // H 722, O 778, L 556 y A 667.
            let [primera, _, _, ultima] = esquinas(&documento, hojas[0], giro, 2.723);
            cerca(
                [
                    (primera[0] + ultima[0]) / 2.0,
                    (primera[1] + ultima[1]) / 2.0,
                ],
                [ancho / 2.0, alto / 2.0],
            );
        }
    }

    #[test]
    fn la_marca_que_no_cabe_se_achica_hasta_tocar_la_orilla() {
        for (giro, ancho, alto) in [(0, 400.0, 600.0), (90, 600.0, 400.0)] {
            let (mut documento, hojas) = una(recortada(giro));
            marcar(&mut documento, &hojas, &marca("HOLAHOLAHOLA", 300.0)).unwrap();
            assert!(tamano(&documento, hojas[0]) < 300.0);
            let caja = esquinas(&documento, hojas[0], giro, 3.0 * 2.723);
            let holgura = caja.map(|[x, y]| x.min(ancho - x).min(y).min(alto - y));
            let menor = holgura.into_iter().fold(f64::INFINITY, f64::min);
            assert!(menor.abs() < 1e-6, "{caja:?}");
        }
    }

    #[test]
    fn la_letra_es_helvetica_sin_incrustar() {
        let (mut documento, hojas) = una(carta());
        numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
        let letra = letras(&documento, hojas[0]);
        let letra = letra.get_deref(b"PaisaLetra", &documento).unwrap();
        let esperada = dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        };
        assert_eq!(letra.as_dict().unwrap(), &esperada);
    }

    #[test]
    fn sin_numeros_de_objeto_libres_no_hay_panico() {
        let (mut documento, hojas) = una(carta());
        documento.max_id = u32::MAX;
        let resultado = numerar(&mut documento, &hojas, &abajo_derecha());
        assert_eq!(resultado, Err(DEMASIADO_GRANDE));
    }

    #[test]
    fn la_transparencia_queda_puesta() {
        let (mut documento, hojas) = una(carta());
        marcar(&mut documento, &hojas, &marca("x", 40.0)).unwrap();
        let operandos = operandos(&documento, hojas[0], "gs");
        let nombre = operandos[0].as_name().unwrap();
        let pagina = documento.get_dictionary(hojas[0]).unwrap();
        let recursos = pagina.get(b"Resources").unwrap().as_dict().unwrap();
        let grupo = recursos.get(b"ExtGState").unwrap().as_dict().unwrap();
        let velo = grupo.get(nombre).unwrap().as_reference().unwrap();
        let velo = documento.get_dictionary(velo).unwrap();
        assert_eq!(velo.get(b"ca").unwrap().as_float().unwrap(), 0.3);
        assert_eq!(velo.get(b"CA").unwrap().as_float().unwrap(), 0.3);
    }

    #[test]
    fn encierra_los_contenidos_originales_vengan_como_vengan() {
        let mut documento = Document::with_version("1.7");
        let uno = documento.add_object(Stream::new(Dictionary::new(), b"uno".to_vec()));
        let dos = documento.add_object(Stream::new(Dictionary::new(), b"dos".to_vec()));
        let lista: Vec<Object> = vec![uno.into(), dos.into()];
        let lista_aparte = documento.add_object(lista.clone());
        let casos: [(Option<Object>, &[&[u8]]); 4] = [
            (Some(lista.into()), &[b"uno", b"dos"]),
            (Some(lista_aparte.into()), &[b"uno", b"dos"]),
            (Some(uno.into()), &[b"uno"]),
            (None, &[]),
        ];
        for (contenido, originales) in casos {
            let mut pagina = carta();
            if let Some(contenido) = contenido {
                pagina.set("Contents", contenido);
            }
            let pagina = documento.add_object(pagina);
            numerar(&mut documento, &[pagina], &abajo_derecha()).unwrap();
            let flujos = contenidos(&documento, pagina);
            let (sello, antes) = flujos.split_last().unwrap();
            let mut esperado: Vec<&[u8]> = vec![b"q\n"];
            esperado.extend(originales);
            esperado.push(b"\nQ\n");
            assert_eq!(antes, esperado);
            assert!(sello.starts_with(b"q\n"));
        }
    }

    fn letras(documento: &Document, pagina: ObjectId) -> Dictionary {
        let pagina = documento.get_dictionary(pagina).unwrap();
        let recursos = pagina.get_deref(b"Resources", documento).unwrap();
        let letras = recursos.as_dict().unwrap().get_deref(b"Font", documento);
        letras.unwrap().as_dict().unwrap().clone()
    }

    #[test]
    fn dos_hojas_que_comparten_recursos_no_los_cambian() {
        let (mut documento, hojas) = documento_con(vec![carta(), carta()], Dictionary::new());
        let fuentes = documento.add_object(dictionary! { "PaisaLetra" => 7, "F1" => 8 });
        let original = dictionary! { "Font" => fuentes };
        let compartidos = documento.add_object(original.clone());
        for &hoja in &hojas {
            let pagina = documento.get_dictionary_mut(hoja).unwrap();
            pagina.set("Resources", compartidos);
        }
        numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
        assert_eq!(documento.get_dictionary(compartidos).unwrap(), &original);
        assert_eq!(documento.get_dictionary(fuentes).unwrap().len(), 2);
        for &hoja in &hojas {
            let letras = letras(&documento, hoja);
            assert_eq!(letras.get(b"PaisaLetra").unwrap().as_i64().unwrap(), 7);
            assert_eq!(letras.get(b"F1").unwrap().as_i64().unwrap(), 8);
            let operandos = operandos(&documento, hoja, "Tf");
            assert_eq!(operandos[0].as_name().unwrap(), b"PaisaLetra1");
            assert!(letras.has(b"PaisaLetra1"));
        }
        let recursos = |hoja| {
            let pagina = documento.get_dictionary(hoja).unwrap();
            pagina.get(b"Resources").unwrap().as_reference().unwrap()
        };
        assert_eq!(recursos(hojas[0]), recursos(hojas[1]));
    }

    #[test]
    fn lo_heredado_del_arbol_se_respeta_y_se_copia_a_la_hoja() {
        let raiz = dictionary! {
            "MediaBox" => rectangulo([0.0, 0.0, 200.0, 300.0]),
            "Rotate" => 90,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => 8 } },
        };
        let pagina = dictionary! { "Type" => "Page" };
        let (mut documento, hojas) = documento_con(vec![pagina.clone(), pagina], raiz);
        numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
        let colocacion = numeros(&documento, hojas[1], "cm");
        assert_eq!(colocacion, [0.0, 1.0, -1.0, 0.0, 200.0, 0.0]);
        for &hoja in &hojas {
            let letras = letras(&documento, hoja);
            assert!(letras.has(b"F1") && letras.has(b"PaisaLetra"));
        }
    }

    #[test]
    fn numerar_y_marcar_se_acumulan_sin_chocar() {
        let (mut documento, hojas) = una(carta());
        let original = documento.add_object(Stream::new(Dictionary::new(), b"original".to_vec()));
        let pagina = documento.get_dictionary_mut(hojas[0]).unwrap();
        pagina.set("Contents", original);
        numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
        marcar(&mut documento, &hojas, &marca("COPIA", 40.0)).unwrap();
        let letras = letras(&documento, hojas[0]);
        assert!(letras.has(b"PaisaLetra") && letras.has(b"PaisaLetra1"));
        let flujos = contenidos(&documento, hojas[0]);
        let abren = flujos.iter().filter(|flujo| *flujo == b"q\n").count();
        let cierran = flujos.iter().filter(|flujo| *flujo == b"\nQ\n").count();
        assert_eq!((flujos.len(), abren, cierran), (7, 2, 2));
        let mut guardado = Vec::new();
        documento.save_to(&mut guardado).unwrap();
        let abierto = Document::load_mem(&guardado).unwrap();
        assert_eq!(abierto.page_iter().count(), 1);
    }

    #[test]
    fn una_pagina_que_no_existe_da_menos_3() {
        let (mut documento, _) = una(carta());
        let resultado = numerar(&mut documento, &[(999, 0)], &abajo_derecha());
        assert_eq!(resultado, Err(SIN_ESA_PAGINA));
    }

    #[test]
    fn los_circulos_no_atoran_y_los_recursos_rotos_se_reportan() {
        let (mut documento, hojas) = una(dictionary! { "Type" => "Page" });
        let circulo = documento.new_object_id();
        documento.set_object(circulo, dictionary! { "Parent" => circulo });
        let pagina = documento.get_dictionary_mut(hojas[0]).unwrap();
        pagina.set("Parent", circulo);
        assert_eq!(numerar(&mut documento, &hojas, &abajo_derecha()), Ok(()));

        let ida = documento.new_object_id();
        let vuelta = documento.add_object(Object::Reference(ida));
        documento.set_object(ida, Object::Reference(vuelta));
        for roto in [Object::Reference(ida), Object::Integer(1)] {
            let pagina = documento.get_dictionary_mut(hojas[0]).unwrap();
            pagina.set("Resources", roto);
            let resultado = numerar(&mut documento, &hojas, &abajo_derecha());
            assert_eq!(resultado, Err(NO_ES_PDF));
        }
    }

    #[test]
    fn las_cajas_al_reves_fuera_o_ausentes_no_descolocan() {
        let mut al_reves = dictionary! { "Type" => "Page" };
        al_reves.set("MediaBox", rectangulo([200.0, 300.0, 0.0, 0.0]));
        al_reves.set("CropBox", rectangulo([900.0, 900.0, 950.0, 950.0]));
        let sin_cajas = dictionary! { "Type" => "Page" };
        for (pagina, ancho) in [(al_reves, 200.0), (sin_cajas, 612.0)] {
            let (mut documento, hojas) = una(pagina);
            numerar(&mut documento, &hojas, &abajo_derecha()).unwrap();
            let colocacion = numeros(&documento, hojas[0], "cm");
            assert_eq!(colocacion, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            let x = numeros(&documento, hojas[0], "Tm")[4];
            cerca([x, 0.0], [ancho - 28.0 - 5.56, 0.0]);
        }
    }
}
