//! Qué claves puede tener cada objeto según el lugar desde el que se llega a él. Lo que no está aquí no sale.

use crate::lectura::{diccionario, hijo, lista, nombre, resolver};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::HashSet;

/// Lo que puede ser un valor. El mismo objeto puede tener varios papeles, y en cada uno se copia distinto.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Papel {
    Numero,
    /// Una lista, que puede traer otras dentro.
    Numeros,
    Logico,
    Nombre,
    /// Un texto técnico, que nadie escribió para que se lea.
    Cadena,
    /// Lo que la persona escribió y se ve o se abre.
    Texto,
    Lista(&'static [Papel]),
    PorNombre(&'static [Papel]),
    /// Unos recursos de la misma clase: el contenido escoge los nombres.
    Categoria(&'static [Papel]),
    Conjunto,

    Catalogo,
    Arbol,
    Hoja,
    Contenido,
    Datos,
    Recursos,

    /// Una forma o una imagen, según su `Subtype`.
    Dibujo,
    Forma,
    Imagen,
    Parametros,
    ParametrosDeJbig2,
    Grupo,
    Trama,
    Sombra,
    Funcion,
    Estado,
    LetraYTamano,
    Mascara,
    Semitono,
    Color,
    Calibrado,
    Perfil,
    Colorantes,
    Proceso,

    Letra,
    Descriptor,
    Programa,
    Codificacion,
    Codigos,
    SistemaCid,

    Capas,
    Vista,
    /// Una capa, un grupo de ellas o una marca, según su `Type`.
    Propiedad,
    Capa,
    Uso,
    AlVer,
    AlImprimir,
    GrupoDeCapas,
    Expresion,
    Marca,

    /// Una nota o un campo, según su `Subtype`.
    Anotacion,
    Nota,
    Apariencias,
    Borde,
    Accion,
    Destino,
    DestinoEnvuelto,
    /// Se lee para pintarlo en la hoja y nunca sale.
    Campo,
    Firma,
}

use Papel::*;

type Papeles = &'static [Papel];
/// Claves separadas por espacios y lo que acepta cada una.
type Filas = &'static [(&'static str, Papeles)];

const NUMERO: Papeles = &[Numero];
const NUMEROS: Papeles = &[Numeros];
const LOGICO: Papeles = &[Logico];
const NOMBRE: Papeles = &[Nombre];
const NOMBRES: Papeles = &[Nombre, Lista(NOMBRE)];
const CADENA: Papeles = &[Cadena];
const TEXTO: Papeles = &[Texto];
const COLOR: Papeles = &[Nombre, Color];
const FUNCION: Papeles = &[Funcion];
const FUNCIONES: Papeles = &[Funcion, Lista(FUNCION)];
const FUNCION_O_NOMBRE: Papeles = &[Funcion, Nombre];
const TRASLADO: Papeles = &[Funcion, Nombre, Lista(FUNCION_O_NOMBRE)];
const FORMA: Papeles = &[Forma];
// Los visores también buscan la capa por su nombre entre los recursos.
const CAPA: Papeles = &[Propiedad, Nombre];
const UNA_CAPA: Papeles = &[Capa];
const NOTA: Papeles = &[Anotacion];
const DESTINO: Papeles = &[Destino, DestinoEnvuelto];

const PARAMETROS: Papeles = &[Parametros, Lista(&[Parametros])];
const DE_JBIG2: Papeles = &[ParametrosDeJbig2, Lista(&[ParametrosDeJbig2])];

const DE_FLUJO: Filas = &[
    ("Length", NUMERO),
    ("Filter", NOMBRES),
    ("DecodeParms", PARAMETROS),
];
const DE_PROCSET: [&[u8]; 5] = [b"PDF", b"Text", b"ImageB", b"ImageC", b"ImageI"];

/// Ni como nombre: así `revisar` los puede buscar en todo el archivo sin saber qué es cada cosa.
pub const NUNCA: [&[u8]; 2] = [b"Metadata", b"PieceInfo"];

/// Lo que ningún objeto que sale dice ser.
pub const NUNCA_ES: [(&[u8], &[u8]); 3] = [
    (b"Type", b"Metadata"),
    (b"Subtype", b"Widget"),
    (b"S", b"JavaScript"),
];

fn filas(papel: Papel) -> Filas {
    match papel {
        Catalogo => &[
            ("Type", NOMBRE),
            ("Pages", &[Arbol]),
            ("OCProperties", &[Capas]),
        ],
        Arbol => &[
            ("Type", NOMBRE),
            ("Count", NUMERO),
            ("Kids", &[Lista(&[Hoja])]),
        ],
        Hoja => &[
            ("Type", NOMBRE),
            ("Parent", &[Arbol]),
            ("Resources", &[Recursos]),
            ("MediaBox CropBox BleedBox TrimBox ArtBox", NUMEROS),
            ("Rotate UserUnit", NUMERO),
            ("Contents", &[Contenido, Lista(&[Contenido])]),
            ("Group", &[Grupo]),
            ("Annots", &[Lista(NOTA)]),
        ],
        Recursos => &[
            ("ProcSet", &[Lista(&[Conjunto])]),
            ("ColorSpace", &[Categoria(COLOR)]),
            ("ExtGState", &[Categoria(&[Estado])]),
            ("Font", &[Categoria(&[Letra])]),
            ("Pattern", &[Categoria(&[Trama])]),
            ("Properties", &[Categoria(&[Propiedad])]),
            ("Shading", &[Categoria(&[Sombra])]),
            ("XObject", &[Categoria(&[Dibujo])]),
        ],
        Forma => &[
            ("Type Subtype", NOMBRE),
            ("FormType", NUMERO),
            ("BBox Matrix", NUMEROS),
            ("Resources", &[Recursos]),
            ("Group", &[Grupo]),
            ("OC", CAPA),
        ],
        // Las abreviadas las leen Firefox y el que dibuja, aunque la norma solo las admite en el contenido.
        Imagen => &[
            ("Type Subtype Intent", NOMBRE),
            ("Width Height BitsPerComponent SMaskInData W H BPC", NUMERO),
            ("ColorSpace CS", COLOR),
            ("ImageMask Interpolate IM I", LOGICO),
            ("Mask", &[Imagen, Numeros]),
            // Algunos escriben que no hay con un nombre.
            ("SMask", &[Imagen, Nombre]),
            ("Matte Decode D", NUMEROS),
            ("OC", CAPA),
            ("DP", PARAMETROS),
            ("F", NOMBRES),
        ],
        Parametros => &[
            (
                "Predictor Colors BitsPerComponent Columns EarlyChange K Rows DamagedRowsBeforeError ColorTransform",
                NUMERO,
            ),
            ("EndOfLine EncodedByteAlign EndOfBlock BlackIs1", LOGICO),
        ],
        // Con todos: la misma imagen puede llevar otro filtro antes.
        ParametrosDeJbig2 => &[
            (
                "Predictor Colors BitsPerComponent Columns EarlyChange K Rows DamagedRowsBeforeError ColorTransform",
                NUMERO,
            ),
            ("EndOfLine EncodedByteAlign EndOfBlock BlackIs1", LOGICO),
            ("JBIG2Globals", &[Datos]),
        ],
        Grupo => &[("Type S", NOMBRE), ("CS", COLOR), ("I K", LOGICO)],
        Trama => &[
            ("Type", NOMBRE),
            ("PatternType PaintType TilingType XStep YStep", NUMERO),
            ("BBox Matrix", NUMEROS),
            ("Resources", &[Recursos]),
            ("Shading", &[Sombra]),
            ("ExtGState", &[Estado]),
        ],
        Sombra => &[
            (
                "ShadingType BitsPerCoordinate BitsPerComponent BitsPerFlag VerticesPerRow",
                NUMERO,
            ),
            ("ColorSpace CS", COLOR),
            ("Background BBox Domain Matrix Coords Decode", NUMEROS),
            ("Extend", &[Lista(LOGICO)]),
            ("AntiAlias", LOGICO),
            ("Function", FUNCIONES),
        ],
        Funcion => &[
            ("FunctionType BitsPerSample Order N", NUMERO),
            ("Domain Range Size Encode Decode C0 C1 Bounds", NUMEROS),
            ("Functions", &[Lista(FUNCION)]),
        ],
        Estado => &[
            ("Type RI", NOMBRE),
            ("LW LC LJ ML FL SM CA ca OPM", NUMERO),
            ("D", NUMEROS),
            ("SA AIS TK OP op", LOGICO),
            ("BM", NOMBRES),
            ("Font", &[LetraYTamano]),
            ("SMask", &[Mascara, Nombre]),
            ("TR TR2", TRASLADO),
            ("HT", &[Semitono, Nombre]),
            ("BG BG2 UCR UCR2", FUNCION_O_NOMBRE),
        ],
        Mascara => &[
            ("Type S", NOMBRE),
            ("G", FORMA),
            ("BC", NUMEROS),
            ("TR", FUNCION_O_NOMBRE),
        ],
        Semitono => &[
            ("Type", NOMBRE),
            (
                "HalftoneType Frequency Angle Width Height Width2 Height2 Xsquare Ysquare",
                NUMERO,
            ),
            ("SpotFunction", &[Funcion, Nombre, Lista(NOMBRE)]),
            ("AccurateScreens", LOGICO),
            ("TransferFunction", FUNCION_O_NOMBRE),
        ],
        Calibrado => &[
            ("WhitePoint BlackPoint Matrix Range", NUMEROS),
            ("Gamma", &[Numero, Numeros]),
        ],
        Perfil => &[("N", NUMERO), ("Alternate", COLOR), ("Range", NUMEROS)],
        Colorantes => &[
            ("Subtype", NOMBRE),
            ("Colorants", &[PorNombre(COLOR)]),
            ("Process", &[Proceso]),
        ],
        Proceso => &[("ColorSpace", COLOR), ("Components", &[Lista(NOMBRE)])],
        Letra => &[
            ("Type Subtype", NOMBRE),
            ("BaseFont", &[Nombre, Cadena]),
            ("FirstChar LastChar DW", NUMERO),
            ("Widths W DW2 W2 FontBBox FontMatrix", NUMEROS),
            ("FontDescriptor", &[Descriptor]),
            ("Encoding", &[Nombre, Codificacion, Codigos]),
            ("ToUnicode", &[Codigos, Nombre]),
            ("DescendantFonts", &[Lista(&[Letra])]),
            ("CIDSystemInfo", &[SistemaCid]),
            ("CIDToGIDMap", &[Datos, Nombre]),
            ("CharProcs", &[PorNombre(FORMA)]),
            ("Resources", &[Recursos]),
        ],
        Descriptor => &[
            ("Type FontStretch", NOMBRE),
            ("FontName", &[Nombre, Cadena]),
            (
                "Flags ItalicAngle Ascent Descent CapHeight XHeight StemV StemH Leading AvgWidth MaxWidth MissingWidth FontWeight",
                NUMERO,
            ),
            ("FontBBox", NUMEROS),
            ("FontFile FontFile2 FontFile3", &[Programa]),
        ],
        Programa => &[("Subtype", NOMBRE), ("Length1 Length2 Length3", NUMERO)],
        Codificacion => &[
            ("Type BaseEncoding", NOMBRE),
            ("Differences", &[Lista(&[Numero, Nombre])]),
        ],
        Codigos => &[
            ("Type", NOMBRE),
            ("CMapName", &[Nombre, Cadena]),
            ("CIDSystemInfo", &[SistemaCid]),
            ("WMode", NUMERO),
            ("UseCMap", &[Codigos, Nombre]),
        ],
        SistemaCid => &[("Registry Ordering", CADENA), ("Supplement", NUMERO)],
        Capas => &[("OCGs", &[Lista(UNA_CAPA)]), ("D", &[Vista])],
        Vista => &[("ON OFF", &[Lista(UNA_CAPA)])],
        Capa => &[
            ("Type", NOMBRE),
            ("Name", TEXTO),
            ("Intent", NOMBRES),
            ("Usage", &[Uso]),
        ],
        Uso => &[("View", &[AlVer]), ("Print", &[AlImprimir])],
        AlVer => &[("ViewState", NOMBRE)],
        AlImprimir => &[("PrintState", NOMBRE)],
        GrupoDeCapas => &[
            ("Type P", NOMBRE),
            ("OCGs", &[Capa, Lista(UNA_CAPA)]),
            ("VE", &[Expresion]),
        ],
        Marca => &[("MCID", NUMERO), ("ActualText", TEXTO)],
        Nota => &[
            ("Type Subtype AS IT RT", NOMBRE),
            ("Rect C IC Border QuadPoints InkList Vertices L", NUMEROS),
            ("F CA ca Q Rotate", NUMERO),
            ("P", &[Hoja]),
            ("AP", &[Apariencias]),
            ("BS", &[Borde]),
            ("OC", CAPA),
            ("Contents", TEXTO),
            ("LE", NOMBRES),
            ("Open PDFIUM_HasGeneratedAP", LOGICO),
            ("Parent Popup IRT", NOTA),
            ("A", &[Accion]),
            ("Dest", DESTINO),
        ],
        Apariencias => &[("N", &[Forma, PorNombre(FORMA)])],
        Borde => &[("Type S", NOMBRE), ("W", NUMERO), ("D", NUMEROS)],
        Accion => &[("Type S", NOMBRE)],
        DestinoEnvuelto => &[("D", &[Destino])],
        Campo => &[
            ("Subtype AS FT", NOMBRE),
            ("Rect", NUMEROS),
            ("F Ff Q", NUMERO),
            ("AP", &[Apariencias]),
            ("OC", CAPA),
            ("Parent", &[Campo]),
            ("V", &[Texto, Nombre, Lista(&[Texto, Nombre]), Datos, Firma]),
            ("Opt", &[Lista(&[Texto, Lista(TEXTO)])]),
            ("DA", CADENA),
        ],
        _ => &[],
    }
}

/// Las de cada acción que puede salir.
fn filas_de_accion(clase: Option<&[u8]>) -> Option<Filas> {
    Some(match clase? {
        b"GoTo" => &[("D", DESTINO)],
        b"URI" => &[("URI", TEXTO)],
        b"Named" => &[("N", NOMBRE)],
        b"SetOCGState" => &[("State", &[Lista(&[Nombre, Capa])]), ("PreserveRB", LOGICO)],
        _ => return None,
    })
}

fn buscar(filas: Filas, clave: &[u8]) -> Option<Papeles> {
    let esta = |claves: &str| claves.split(' ').any(|una| una.as_bytes() == clave);
    let fila = filas.iter().find(|(claves, _)| esta(claves));
    fila.map(|&(_, papeles)| papeles)
}

/// De qué está hecho un valor escrito en un contenido.
#[derive(Clone, Copy, Default)]
pub struct Hechura {
    pub en_lista: bool,
    pub textos: bool,
    pub nombres: bool,
    pub numeros: bool,
    pub logicos: bool,
    pub diccionarios: bool,
    pub palabras: bool,
}

impl Hechura {
    fn no_trae_nada(self) -> bool {
        let Self {
            en_lista: _,
            textos,
            nombres,
            numeros,
            logicos,
            diccionarios,
            palabras,
        } = self;
        !(textos || nombres || numeros || logicos || diccionarios || palabras)
    }

    fn cabe_en(self, papel: Papel) -> bool {
        let Self {
            en_lista,
            textos,
            nombres,
            numeros,
            logicos,
            diccionarios,
            palabras,
        } = self;
        let solo = |lo_suyo: bool| {
            let cuantos = [textos, nombres, numeros, logicos, diccionarios, palabras];
            lo_suyo && cuantos.into_iter().filter(|&uno| uno).count() == 1
        };
        match papel {
            Numero => !en_lista && solo(numeros),
            Numeros => en_lista && solo(numeros),
            Logico => !en_lista && solo(logicos),
            Nombre => !en_lista && solo(nombres),
            Texto => !en_lista && solo(textos),
            Parametros => !en_lista && solo(diccionarios),
            Lista(papeles) => {
                let uno = Self {
                    en_lista: false,
                    ..self
                };
                en_lista && papeles.iter().any(|&papel| uno.cabe_en(papel))
            }
            Color => en_lista && !diccionarios && !palabras,
            _ => false,
        }
    }
}

/// Si esa clave puede salir en un diccionario escrito en un contenido y si acepta ese valor.
/// `None` si no está en la tabla.
pub fn cabe_en_el_contenido(papel: Papel, clave: &[u8], hechura: Hechura) -> Option<bool> {
    let papeles = papeles_en_el_contenido(papel, clave)?;
    // Un nulo o una lista vacía valen en cualquier lugar.
    Some(hechura.no_trae_nada() || papeles.iter().any(|&papel| hechura.cabe_en(papel)))
}

pub fn papeles_en_el_contenido(papel: Papel, clave: &[u8]) -> Option<Papeles> {
    let de_flujo = || match clave {
        b"L" => Some(NUMERO),
        clave => buscar(DE_FLUJO, clave),
    };
    let suyos = buscar(filas(papel), clave);
    suyos.or_else(|| (papel == Imagen).then(de_flujo).flatten())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Escogido {
    Papel(Papel),
    /// Un nulo o lo que ya no está en el archivo: vale en cualquier lugar.
    Nada,
    /// No sale, y no cambia lo que se ve.
    Fuera,
    /// No es de lo que acepta el lugar: algún visor podría haberlo entendido.
    Ajeno,
}

pub struct Tabla<'a> {
    documento: &'a Document,
    /// Las que nombra el catálogo: valen como capas aunque no lo digan.
    capas: HashSet<ObjectId>,
}

impl<'a> Tabla<'a> {
    pub fn de(documento: &'a Document) -> Self {
        let catalogo = documento.catalog().ok();
        let propiedades = catalogo.and_then(|de| hijo(documento, de, b"OCProperties"));
        let capas = propiedades.map_or(&[][..], |de| lista(documento, de, b"OCGs"));
        let capas = capas.iter().filter_map(|capa| capa.as_reference().ok());
        Self {
            documento,
            capas: capas.collect(),
        }
    }

    /// `None` si esa clave no sale.
    pub fn acepta(&self, papel: Papel, de: &Dictionary, clave: &[u8]) -> Option<Papeles> {
        if let Some(papeles) = buscar(filas(papel), clave) {
            return Some(papeles);
        }
        match papel {
            PorNombre(papeles) | Categoria(papeles) => (!NUNCA.contains(&clave)).then_some(papeles),
            Accion => buscar(
                filas_de_accion(nombre(self.documento, de, b"S")).unwrap_or(&[]),
                clave,
            ),
            // El ícono; en las demás es un dato que nadie muestra.
            Nota if clave == b"Name" && nombre(self.documento, de, b"Subtype") == Some(b"Text") => {
                Some(NOMBRE)
            }
            // Con qué letra se escribe; las demás no escriben nada.
            Nota if clave == b"DA"
                && nombre(self.documento, de, b"Subtype") == Some(b"FreeText") =>
            {
                Some(&[Cadena, Nombre])
            }
            // Uno por cada tinta, con el nombre de la tinta.
            Semitono if clave != b"HalftoneName" && !NUNCA.contains(&clave) => {
                let clase = de.get(b"HalftoneType").ok();
                let clase = clase.map(|clase| resolver(self.documento, clase));
                (clase == Some(&Object::Integer(5))).then_some(&[Semitono][..])
            }
            _ => None,
        }
    }

    /// Lo mismo para las claves que solo tienen los flujos.
    pub fn acepta_en_flujo(&self, papel: Papel, de: &Dictionary, clave: &[u8]) -> Option<Papeles> {
        let papeles = buscar(DE_FLUJO, clave).or_else(|| self.acepta(papel, de, clave))?;
        let es_de_jbig2 = |filtro: &[u8]| {
            let suyo = de.get(filtro).map(|suyo| resolver(self.documento, suyo));
            let es = |uno: &Object| {
                let uno = resolver(self.documento, uno).as_name();
                uno.is_ok_and(|uno| uno == b"JBIG2Decode")
            };
            suyo.is_ok_and(|suyo| es(suyo) || suyo.as_array().is_ok_and(|unos| unos.iter().any(es)))
        };
        let con_jbig2 = papeles == PARAMETROS && (es_de_jbig2(b"Filter") || es_de_jbig2(b"F"));
        Some(if con_jbig2 { DE_JBIG2 } else { papeles })
    }

    /// Si no lee nada más que sus claves, aunque venga como flujo.
    pub fn no_usa_su_cuerpo(&self, papel: Papel, de: &Dictionary) -> bool {
        let clase = |clave: &[u8]| {
            let clase = de.get(clave).ok();
            clase.and_then(|clase| resolver(self.documento, clase).as_i64().ok())
        };
        match papel {
            Funcion => matches!(clase(b"FunctionType"), Some(2 | 3)),
            Sombra => matches!(clase(b"ShadingType"), Some(1..=3)),
            Trama => clase(b"PatternType") == Some(2),
            Semitono => matches!(clase(b"HalftoneType"), Some(1 | 5)),
            _ => false,
        }
    }

    /// Lo que acepta cada lugar de una lista; `None` en los que no salen.
    pub fn acepta_en_lista(&self, papel: Papel, partes: &[Object], cual: usize) -> Option<Papeles> {
        Some(match papel {
            Lista(papeles) => papeles,
            Numeros => &[Numero, Numeros],
            Expresion => &[Nombre, Capa, Expresion],
            LetraYTamano => [&[Letra, Nombre], NUMERO].get(cual).copied()?,
            Destino if cual == 0 => &[Hoja, Numero],
            Destino => &[Nombre, Numero],
            Color => {
                let primero = resolver(self.documento, partes.first()?).as_name().ok();
                let lo_demas: &[Papeles] = match primero {
                    Some(b"CalGray" | b"CalRGB" | b"Lab") => &[&[Calibrado]],
                    Some(b"ICCBased") => &[&[Perfil]],
                    Some(b"Indexed" | b"I") => &[COLOR, NUMERO, &[Cadena, Datos]],
                    Some(b"Pattern") => &[COLOR],
                    Some(b"Separation" | b"DeviceN") => &[NOMBRES, COLOR, FUNCION, &[Colorantes]],
                    _ => &[],
                };
                match cual.checked_sub(1) {
                    Some(cual) => lo_demas.get(cual).copied()?,
                    None => COLOR,
                }
            }
            _ => return None,
        })
    }

    /// Cuál de los papeles que acepta un lugar tiene ahí un valor.
    pub fn escoger(&self, papeles: &[Papel], valor: &Object) -> Escogido {
        let resuelto = resolver(self.documento, valor);
        if resuelto.is_null() {
            return Escogido::Nada;
        }
        let elegido = papeles
            .iter()
            .map(|&papel| self.le_queda(papel, valor, resuelto));
        elegido
            .into_iter()
            .find(|&escogido| escogido != Escogido::Ajeno)
            .unwrap_or(Escogido::Ajeno)
    }

    fn le_queda(&self, papel: Papel, valor: &Object, resuelto: &Object) -> Escogido {
        let de = diccionario(resuelto);
        let es_flujo = matches!(resuelto, Object::Stream(_));
        let dice = |clave: &[u8]| nombre(self.documento, de?, clave);
        let cabe = match papel {
            Numero => matches!(resuelto, Object::Integer(_) | Object::Real(_)),
            Logico => matches!(resuelto, Object::Boolean(_)),
            Nombre => matches!(resuelto, Object::Name(_)),
            Cadena | Texto => matches!(resuelto, Object::String(..)),
            Conjunto => {
                let conocido = resuelto
                    .as_name()
                    .is_ok_and(|uno| DE_PROCSET.contains(&uno));
                return if conocido {
                    Escogido::Papel(papel)
                } else {
                    Escogido::Fuera
                };
            }
            Numeros | Lista(_) | LetraYTamano | Destino | Expresion => {
                matches!(resuelto, Object::Array(_))
            }
            Color => resuelto
                .as_array()
                .is_ok_and(|partes| self.es_color(partes)),
            Hoja => matches!(valor, Object::Reference(_)) && de.is_some() && !es_flujo,
            Contenido | Datos | Forma | Imagen | Perfil | Programa | Codigos => es_flujo,
            Trama | Sombra | Funcion | Semitono => de.is_some(),
            // De un flujo solo se toman sus claves.
            Recursos | Categoria(_) => de.is_some(),
            Dibujo => {
                return match dice(b"Subtype") {
                    Some(b"Image") if es_flujo => Escogido::Papel(Imagen),
                    Some(b"Form") if es_flujo => Escogido::Papel(Forma),
                    _ => Escogido::Ajeno,
                };
            }
            Propiedad => {
                let listada = valor
                    .as_reference()
                    .is_ok_and(|capa| self.capas.contains(&capa));
                return match (de, dice(b"Type")) {
                    (None, _) => Escogido::Ajeno,
                    (_, Some(b"OCMD")) if !es_flujo => Escogido::Papel(GrupoDeCapas),
                    (_, Some(b"OCG")) if !es_flujo => Escogido::Papel(Capa),
                    _ if listada && !es_flujo => Escogido::Papel(Capa),
                    // Chrome toma por grupo todo lo que no dice ser una capa.
                    (Some(de), _) if !es_flujo && (de.has(b"OCGs") || de.has(b"VE")) => {
                        Escogido::Papel(GrupoDeCapas)
                    }
                    _ => Escogido::Papel(Marca),
                };
            }
            // Un número o un texto en su lugar no lo dibuja nadie.
            Anotacion if de.is_none() => return Escogido::Fuera,
            Anotacion if es_flujo => false,
            Anotacion => {
                return Escogido::Papel(match dice(b"Subtype") {
                    Some(b"Widget") => Campo,
                    _ => Nota,
                });
            }
            Accion => {
                let conocida = filas_de_accion(dice(b"S")).is_some();
                return match de {
                    Some(_) if conocida => Escogido::Papel(Accion),
                    _ => Escogido::Fuera,
                };
            }
            _ => de.is_some() && !es_flujo,
        };
        if cabe {
            Escogido::Papel(papel)
        } else {
            Escogido::Ajeno
        }
    }

    /// Una lista de uno es el color que lleva dentro.
    fn es_color(&self, partes: &[Object]) -> bool {
        let primero = partes.first().map(|uno| resolver(self.documento, uno));
        let familia = primero.and_then(|uno| uno.as_name().ok());
        partes.len() == 1
            || matches!(
                familia,
                Some(
                    b"CalGray"
                        | b"CalRGB"
                        | b"Lab"
                        | b"ICCBased"
                        | b"Indexed"
                        | b"I"
                        | b"Pattern"
                        | b"Separation"
                        | b"DeviceN"
                        | b"DeviceGray"
                        | b"DeviceRGB"
                        | b"DeviceCMYK"
                        | b"G"
                        | b"RGB"
                        | b"CMYK"
                )
            )
    }

    /// Si todo lo que cuelga del catálogo está en la tabla y ningún campo se quedó.
    pub fn solo_lo_conocido(&self) -> bool {
        let Ok(raiz) = self.documento.trailer.get(b"Root") else {
            return false;
        };
        let mut vistos = HashSet::new();
        let mut pendientes: Vec<(Papeles, &Object)> = vec![(&[Catalogo], raiz)];
        while let Some((papeles, valor)) = pendientes.pop() {
            let papel = match self.escoger(papeles, valor) {
                Escogido::Nada => continue,
                Escogido::Papel(papel) if papel != Campo => papel,
                _ => return false,
            };
            if let Object::Reference(id) = valor
                && !vistos.insert((*id, papel))
            {
                continue;
            }
            let resuelto = resolver(self.documento, valor);
            if let Object::Array(partes) = resuelto {
                for (cual, parte) in partes.iter().enumerate() {
                    let Some(papeles) = self.acepta_en_lista(papel, partes, cual) else {
                        return false;
                    };
                    pendientes.push((papeles, parte));
                }
            } else if let Some(de) = diccionario(resuelto) {
                let es_flujo = matches!(resuelto, Object::Stream(_));
                for (clave, uno) in de {
                    let papeles = if es_flujo {
                        self.acepta_en_flujo(papel, de, clave)
                    } else {
                        self.acepta(papel, de, clave)
                    };
                    let Some(papeles) = papeles else {
                        return false;
                    };
                    pendientes.push((papeles, uno));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::carga::pruebas::{CONTENIDO, HOJA};
    use crate::casos::escribir;
    use crate::limpieza::diccionario_mut;
    use crate::recorrido::exportada;

    #[test]
    fn lo_que_dice_ser_otra_cosa_no_detiene_la_descarga() {
        let forma =
            |mas: &str| format!("<<{mas} /BBox [0 0 9 9] /Length 1>>\nstream\nq\nendstream");
        let trama = "/PatternType 1 /PaintType 1 /TilingType 1 /XStep 9 /YStep 9";
        for (categoria, de) in [
            (
                "Pattern",
                forma(&format!("/Type /Metadata /Subtype /XML {trama}")),
            ),
            ("Pattern", forma(&format!("/Type 7 0 R {trama}"))),
            ("XObject", forma("/Type /Metadata /Subtype /Form")),
            ("XObject", forma("/Subtype /Form /Group <</S /JavaScript>>")),
            (
                "ExtGState",
                "<</SMask <</S /Alpha /G 8 0 R>> /Type /Metadata>>".to_owned(),
            ),
        ] {
            let nombra = if categoria == "Pattern" {
                "/Pattern cs /R scn 0 0 9 9 re f"
            } else if categoria == "XObject" {
                "/R Do"
            } else {
                "/R gs"
            };
            let recursos = format!("/Resources <</{categoria} <</R 6 0 R>>>>");
            let hoja = HOJA[2].replace("/Annots [5 0 R]", &recursos);
            let usa = format!(
                "4 0 obj\n<</Length {}>>\nstream\n{nombra}\nendstream\nendobj\n",
                nombra.len()
            );
            let recurso = format!("6 0 obj\n{de}\nendobj\n");
            let suelta = format!(
                "8 0 obj\n{}\nendobj\n",
                forma("/Type /Metadata /Subtype /Widget")
            );
            let pdf = escribir(&[
                HOJA[0],
                HOJA[1],
                &hoja,
                &usa,
                &recurso,
                "7 0 obj\n/Metadata\nendobj\n",
                &suelta,
            ]);
            let (_, hecho, dudas) = exportada(pdf.as_bytes());
            assert!(hecho.contains("/BBox"), "{de}\n{hecho}");
            for fuera in ["Metadata", "Widget", "JavaScript"] {
                assert!(!hecho.contains(fuera), "{de}\n{hecho}");
            }
            assert_eq!(dudas, 1, "{de}\n{hecho}");
        }
    }

    /// Los objetos de un PDF que usa cada papel, uno por renglón: el número, el papel y lo que trae.
    /// `[]` es el lugar donde se mete la clave desconocida.
    const TODOS: &str = "\
10 Contenido <<[] /Length 219>>|/G gs /P scn /P2 scn /C cs /C2 cs /C3 cs /C4 cs /Sh sh /Fo Do /Im Do BT /F 9 Tf /F0 9 Tf /F3 9 Tf (a) Tj ET /OC /L BDC EMC /OC /LL BDC EMC /X /M BDC EMC /X /M2 DP
11 Recursos <<[] /ProcSet [/PDF] /ExtGState <</G 12 0 R>> /Pattern <</P 13 0 R /P2 14 0 R>> /ColorSpace <</C 15 0 R /C2 16 0 R /C3 17 0 R /C4 18 0 R>> /Shading <</Sh 19 0 R>> /XObject <</Fo 20 0 R /Im 21 0 R>> /Font <</F 22 0 R /F0 23 0 R /F3 24 0 R>> /Properties <</L 25 0 R /LL 26 0 R /M 27 0 R /M2 27 0 R>>>>
12 Estado <<[] /CA 1 /Font [22 0 R 9] /SMask 28 0 R /TR 29 0 R /HT 30 0 R /BG 29 0 R>>
13 Trama <<[] /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 /Resources <<>> /Length 1>>|q
14 Trama <<[] /PatternType 2 /Shading 19 0 R /ExtGState 31 0 R>>
15 Color [/ICCBased 32 0 R]
16 Color [/CalRGB 33 0 R]
17 Color [/Indexed /DeviceGray 0 34 0 R]
18 Color [/DeviceN [/A /B] /DeviceGray 29 0 R 35 0 R]
19 Sombra <<[] /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 9 9] /Function 36 0 R>>
20 Forma <<[] /Type /XObject /Subtype /Form /BBox [0 0 9 9] /Group 37 0 R /Resources <<>> /Length 1>>|q
21 Imagen <<[] /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /SMask 38 0 R /DecodeParms 39 0 R /Length 1>>|x
22 Letra <<[] /Type /Font /Subtype /TrueType /BaseFont /A /FirstChar 97 /LastChar 97 /Widths [500] /FontDescriptor 40 0 R /Encoding 41 0 R /ToUnicode 42 0 R>>
23 Letra <<[] /Type /Font /Subtype /Type0 /BaseFont /A /Encoding 42 0 R /DescendantFonts [43 0 R]>>
24 Letra <<[] /Type /Font /Subtype /Type3 /FontMatrix [1 0 0 1 0 0] /FontBBox [0 0 1 1] /FirstChar 97 /LastChar 97 /Widths [1] /Encoding <</Differences [97 /a]>> /CharProcs <</a 44 0 R>> /Resources <<>>>>
25 Capa <<[] /Type /OCG /Name (capa) /Usage 45 0 R>>
26 GrupoDeCapas <<[] /Type /OCMD /OCGs [25 0 R] /VE [/Not 25 0 R]>>
27 Marca <<[] /MCID 0>>
28 Mascara <<[] /S /Luminosity /G 46 0 R /BC [0]>>
29 Funcion <<[] /FunctionType 2 /Domain [0 1] /C0 [0] /C1 [1] /N 1>>
30 Semitono <<[] /Type /Halftone /HalftoneType 1 /Frequency 9 /Angle 0 /SpotFunction /Round /HalftoneName (SECRETO)>>
31 Estado <<[] /ca 1>>
32 Perfil <<[] /N 1 /Alternate /DeviceGray /Length 1>>|x
33 Calibrado <<[] /WhitePoint [1 1 1]>>
34 Datos <<[] /Length 1>>|x
35 Colorantes <<[] /Subtype /DeviceN /Colorants <</A /DeviceGray>> /Process 47 0 R /MixingHints <</S (SECRETO)>>>>
36 Funcion <<[] /FunctionType 3 /Domain [0 1] /Functions [29 0 R] /Bounds [] /Encode [0 1]>>
37 Grupo <<[] /S /Transparency /CS /DeviceGray>>
38 Imagen <<[] /Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray /Length 1>>|x
39 Parametros <<[] /K 0>>
40 Descriptor <<[] /Type /FontDescriptor /FontName /A /Flags 4 /FontFile2 48 0 R>>
41 Codificacion <<[] /Type /Encoding /Differences [97 /a]>>
42 Codigos <<[] /Type /CMap /CMapName /A /CIDSystemInfo 49 0 R /Length 1>>|x
43 Letra <<[] /Type /Font /Subtype /CIDFontType2 /BaseFont /A /CIDSystemInfo 49 0 R /FontDescriptor 40 0 R /CIDToGIDMap 34 0 R /W [0 [1]]>>
44 Forma <<[] /Length 1>>|q
45 Uso <<[] /View 50 0 R /Print 51 0 R>>
46 Forma <<[] /Subtype /Form /BBox [0 0 9 9] /Resources <<>> /Length 1>>|q
47 Proceso <<[] /ColorSpace /DeviceGray /Components [/A]>>
48 Programa <<[] /Length1 1 /Length 1>>|x
49 SistemaCid <<[] /Registry (Adobe) /Ordering (Identity) /Supplement 0>>
50 AlVer <<[] /ViewState /ON>>
51 AlImprimir <<[] /PrintState /ON>>
52 Nota <<[] /Type /Annot /Subtype /Stamp /Rect [0 0 9 9] /AP 53 0 R /BS 54 0 R /Contents (nota)>>
53 Apariencias <<[] /N 46 0 R>>
54 Borde <<[] /W 1>>
55 Nota <<[] /Type /Annot /Subtype /Link /Rect [0 0 9 9] /A 56 0 R>>
56 Accion <<[] /S /URI /URI (https://ejemplo.mx)>>
57 Nota <<[] /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest 58 0 R>>
58 DestinoEnvuelto <<[] /D [3 0 R /Fit]>>
59 Grupo <<[] /S /Transparency>>
60 Vista <<[] /ON [25 0 R]>>
61 Campo <<[] /Subtype /Widget /FT /Tx /V (campo) /Rect [0 0 9 9] /AP <</N 46 0 R>>>>";

    const PARTIDA: [&str; 6] = [
        "1 0 obj\n<</Type /Catalog /Pages 2 0 R /OCProperties <</OCGs [25 0 R] /D 60 0 R>>>>\nendobj\n",
        "2 0 obj\n<</Type /Pages /Count 2 /Kids [3 0 R 4 0 R]>>\nendobj\n",
        "3 0 obj\n<<[] /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 10 0 R /Resources 11 0 R /Group 59 0 R /Annots [61 0 R 52 0 R 55 0 R 57 0 R]>>\nendobj\n",
        "4 0 obj\n<</Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents 5 0 R>>\nendobj\n",
        "5 0 obj\n<</Length 9>>\nstream\n(SECRETO)\nendstream\nendobj\n",
        "6 0 obj\n<</Suelto (SECRETO)>>\nendobj\n",
    ];

    /// El PDF con `mas` en el objeto `donde`; `0` si en ninguno.
    fn con(donde: usize, mas: &str) -> Vec<u8> {
        let mut objetos: Vec<String> = PARTIDA.iter().map(ToString::to_string).collect();
        for renglon in TODOS.lines() {
            let mut partes = renglon.splitn(3, ' ');
            let numero = partes.next().unwrap();
            let cuerpo = partes.nth(1).unwrap();
            let (de, datos) = cuerpo.split_once('|').unwrap_or((cuerpo, ""));
            let mut objeto = format!("{numero} 0 obj\n{de}\n");
            if !datos.is_empty() {
                // El largo de verdad, para no contarlo a mano.
                let desde = objeto.rfind("/Length ").unwrap();
                objeto.truncate(desde);
                objeto += &format!("/Length {}>>\nstream\n{datos}\nendstream\n", datos.len());
            }
            objetos.push(objeto + "endobj\n");
        }
        for objeto in &mut objetos {
            let suyo = objeto.starts_with(&format!("{donde} 0 obj"));
            *objeto = objeto.replacen("[] ", if suyo { mas } else { "" }, 1);
        }
        let partes: Vec<&str> = objetos.iter().map(String::as_str).collect();
        escribir(&partes).into_bytes()
    }

    #[test]
    fn todo_lo_que_esta_en_la_tabla_sale_sin_dudas() {
        let (_, hecho, dudas) = exportada(&con(0, ""));
        assert_eq!(dudas, 0, "{hecho}");
        for esta in [
            "/ICCBased",
            "/CalRGB",
            "/Indexed",
            "/DeviceN",
            "/Colorants",
            "/Process",
            "/Luminosity",
            "/Halftone",
            "/TR",
            "/BG",
            "/OCMD",
            "/VE",
            "(capa)",
            "/ViewState",
            "/PrintState",
            "/FontFile2",
            "/CMapName",
            "/DescendantFonts",
            "/CharProcs",
            "/CIDToGIDMap",
            "/DecodeParms",
            "/SMask",
            "(nota)",
            "ejemplo.mx",
            "/Fit",
            "/BS",
            "/OCProperties",
        ] {
            assert!(hecho.contains(esta), "{esta}\n{hecho}");
        }
        for fuera in [
            "SECRETO",
            "Widget",
            "(campo)",
            "HalftoneName",
            "MixingHints",
        ] {
            assert!(!hecho.contains(fuera), "{fuera}\n{hecho}");
        }
    }

    /// La hoja 1 con un recurso de más, de lo que diga `de`.
    fn con_recurso(categoria: &str, de: &str) -> (String, i32) {
        let hoja = HOJA[2].replace(
            "/Annots [5 0 R]",
            &format!("/Resources <</{categoria} <</R 6 0 R>>>>"),
        );
        let recurso = format!("6 0 obj\n{de}\nendobj\n");
        let otro = "7 0 obj\n<</Length 7>>\nstream\nSECRETO\nendstream\nendobj\n";
        let nombra = match categoria {
            "Pattern" => "/Pattern cs /R scn 0 0 9 9 re f",
            "Shading" => "/R sh",
            "XObject" => "/R Do",
            _ => "/R gs",
        };
        let usa = format!(
            "4 0 obj\n<</Length {}>>\nstream\n{nombra}\nendstream\nendobj\n",
            nombra.len()
        );
        let pdf = escribir(&[HOJA[0], HOJA[1], &hoja, &usa, &recurso, otro]);
        let (_, hecho, dudas) = exportada(pdf.as_bytes());
        (hecho, dudas)
    }

    #[test]
    fn lo_que_no_usa_su_cuerpo_sale_sin_el() {
        let funcion = "/FunctionType 2 /Domain [0 1] /N 1";
        let eje = "/ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 9 9]";
        let cuerpo = "/Length 7>>\nstream\nSECRETO\nendstream";
        for (categoria, de, queda) in [
            (
                "Shading",
                format!("<<{eje} /Function <<{funcion}>> {cuerpo}"),
                "/Coords",
            ),
            (
                "Pattern",
                format!("<</PatternType 2 /Shading <<{eje} /Function <<{funcion}>>>> {cuerpo}"),
                "/Coords",
            ),
        ] {
            let (hecho, dudas) = con_recurso(categoria, &de);
            assert!(hecho.contains(queda), "{de}\n{hecho}");
            assert!(!hecho.contains("SECRETO"), "{de}\n{hecho}");
            assert_eq!(dudas, 0, "{de}\n{hecho}");
        }
        // El de las que sí lo usan se queda.
        let malla = "/ShadingType 4 /ColorSpace /DeviceGray /BitsPerCoordinate 8 /BitsPerComponent 8 /BitsPerFlag 8 /Decode [0 1 0 1 0 1]";
        let (hecho, _) = con_recurso("Shading", &format!("<<{malla} {cuerpo}"));
        assert!(hecho.contains("SECRETO"), "{hecho}");
    }

    #[test]
    fn a_un_recurso_escrito_en_su_lugar_tampoco_se_le_quita_nada_sin_dudas() {
        let raro = "[/Indexed [/CalCMYK <</WhitePoint [1 1 1]>>] 0 <00FFFF00>]";
        let type3 = "<</Subtype /Type3 /FirstChar (a) /CharProcs <<>>>>";
        for (categoria, de, usa) in [
            ("ColorSpace", raro, "/R cs 0 sc 0 0 9 9 re f"),
            (
                "ColorSpace",
                "[/Separation /A [/CalCMYK <<>>] 7 0 R]",
                "/R cs 1 sc 0 0 9 9 re f",
            ),
            ("ExtGState", "<</ca (0.2)>>", "/R gs 0 0 9 9 re f"),
            ("Font", type3, "/R 9 Tf"),
        ] {
            let largo = usa.len();
            for (contenido, espera) in [(usa.to_owned(), 1), (format!("{:largo$}", "q"), 0)] {
                for aparte in [false, true] {
                    let lugar = if aparte { "6 0 R" } else { de };
                    let recursos = format!("/Resources <</{categoria} <</R {lugar}>>>>");
                    let hoja = HOJA[2].replace("/Annots [5 0 R]", &recursos);
                    let usa = format!(
                        "4 0 obj\n<</Length {largo}>>\nstream\n{contenido}\nendstream\nendobj\n"
                    );
                    let suelto = format!("6 0 obj\n{de}\nendobj\n");
                    let pdf = escribir(&[HOJA[0], HOJA[1], &hoja, &usa, &suelto]);
                    let (_, hecho, dudas) = exportada(pdf.as_bytes());
                    assert_eq!(dudas, espera, "{de} {contenido} {aparte}\n{hecho}");
                }
            }
        }
    }

    #[test]
    fn un_grupo_de_capas_que_no_dice_serlo_se_queda_con_sus_capas() {
        let catalogo = "1 0 obj\n<</Type /Catalog /Pages 2 0 R /OCProperties <</OCGs [6 0 R] /D <</OFF [6 0 R]>>>>>>\nendobj\n";
        let hoja = HOJA[2].replace("/Annots [5 0 R]", "/Resources <</Properties <</L 5 0 R>>>>");
        let contenido = "/OC /L BDC 0 0 9 9 re f EMC";
        let usa = format!(
            "4 0 obj\n<</Length {}>>\nstream\n{contenido}\nendstream\nendobj\n",
            contenido.len()
        );
        let capa = "6 0 obj\n<</Type /OCG /Name (a)>>\nendobj\n";
        for (de, queda) in [
            ("/Type /Ocmd /OCGs [6 0 R]", b"OCGs".as_slice()),
            ("/OCGs 6 0 R /P /AllOn", b"P"),
            ("/VE [/Not 6 0 R]", b"VE"),
        ] {
            let grupo = format!("5 0 obj\n<<{de} /Otra (SECRETO)>>\nendobj\n");
            let pdf = escribir(&[catalogo, HOJA[1], &hoja, &usa, &grupo, capa]);
            let (salida, hecho, dudas) = exportada(pdf.as_bytes());
            // Las del catálogo también se llaman así.
            let sale = salida.objects.values().filter_map(|uno| uno.as_dict().ok());
            let mut sale = sale.filter(|uno| !uno.has_type(b"Catalog"));
            assert!(sale.any(|uno| uno.has(queda)), "{de}\n{hecho}");
            assert!(!hecho.contains("SECRETO"), "{de}\n{hecho}");
            assert_eq!(dudas, 0, "{de}\n{hecho}");
        }
    }

    #[test]
    fn una_tinta_con_nombre_prohibido_no_detiene_la_descarga() {
        let trama = "<</HalftoneType 1 /Frequency 9 /Angle 0 /SpotFunction /Round>>";
        let de =
            format!("<</HT <</HalftoneType 5 /Default {trama} /Metadata {trama} /Cyan {trama}>>>>");
        let (hecho, _) = con_recurso("ExtGState", &de);
        assert!(hecho.contains("/Cyan"), "{hecho}");
        assert!(!hecho.contains("/Metadata"), "{hecho}");
    }

    #[test]
    fn lo_que_comparten_las_jbig2_solo_sale_con_una_de_ellas() {
        let imagen = |mas: &str| {
            format!(
                "<</Subtype /Image /Width 1 /Height 1 /BitsPerComponent 1 /ColorSpace /DeviceGray {mas} /Length 1>>\nstream\nx\nendstream"
            )
        };
        let suyos = "<</K 0 /JBIG2Globals 7 0 R>>";
        for (mas, sale) in [
            (format!("/DecodeParms {suyos}"), false),
            (
                format!("/Filter /CCITTFaxDecode /DecodeParms {suyos}"),
                false,
            ),
            (format!("/Filter /JBIG2Decode /DecodeParms {suyos}"), true),
            (
                format!(
                    "/Filter [/FlateDecode /JBIG2Decode] /DecodeParms [<</Predictor 12>> {suyos}]"
                ),
                true,
            ),
        ] {
            let (hecho, _) = con_recurso("XObject", &imagen(&mas));
            assert_eq!(hecho.contains("JBIG2Globals"), sale, "{mas}\n{hecho}");
            assert_eq!(hecho.contains("SECRETO"), sale, "{mas}\n{hecho}");
            assert!(
                !mas.contains("Predictor") || hecho.contains("/Predictor"),
                "{hecho}"
            );
        }
    }

    #[test]
    fn con_que_letra_se_escribe_solo_sale_en_las_de_texto_libre() {
        for (clase, sale) in [("FreeText", true), ("Square", false), ("Stamp", false)] {
            let nota = format!(
                "5 0 obj\n<</Subtype /{clase} /Rect [0 0 9 9] /DA (SECRETO) /Contents (a)>>\nendobj\n"
            );
            let pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO, &nota]);
            let (_, hecho, _) = exportada(pdf.as_bytes());
            assert_eq!(hecho.contains("SECRETO"), sale, "{clase}\n{hecho}");
        }
    }

    #[test]
    fn una_clave_desconocida_no_sale_de_ningun_objeto_ni_da_dudas() {
        let (_, limpio, _) = exportada(&con(0, ""));
        let largo = limpio.len();
        let con_clave = TODOS.lines().filter(|renglon| renglon.contains("[] "));
        let numeros = con_clave.map(|renglon| renglon.split(' ').next().unwrap().parse().unwrap());
        for numero in numeros.chain([3]) {
            for mas in [
                "/Inventada (SECRETO) ",
                "/Inventada 5 0 R ",
                "/Inventada 6 0 R ",
                "/Inventada [<</Otra 4 0 R>>] ",
                "/Metadata 5 0 R /PieceInfo <</App (SECRETO)>> /LastModified (SECRETO) ",
            ] {
                let (_, hecho, dudas) = exportada(&con(numero, mas));
                for fuera in [
                    "SECRETO",
                    "Inventada",
                    "Metadata",
                    "PieceInfo",
                    "LastModified",
                ] {
                    assert!(!hecho.contains(fuera), "{numero} {mas}\n{hecho}");
                }
                assert_eq!(dudas, 0, "{numero} {mas}\n{hecho}");
                assert_eq!(hecho.len(), largo, "{numero} {mas}\n{hecho}");
            }
        }
    }

    #[test]
    fn una_clave_con_otra_forma_no_sale_y_da_dudas() {
        for (numero, mas) in [
            (3, "/UserUnit (SECRETO) "),
            (12, "/LW (SECRETO) "),
            (12, "/BM [(SECRETO)] "),
            (12, "/BG2 (SECRETO) "),
            (13, "/Matrix (SECRETO) "),
            (13, "/Matrix [1 0 0 1 0 (SECRETO)] "),
            (19, "/Background 5 0 R "),
            (20, "/FormType (SECRETO) "),
            (20, "/OC (SECRETO) "),
            (21, "/Intent (SECRETO) "),
            (21, "/Decode [<</A (SECRETO)>>] "),
            (22, "/DW (SECRETO) "),
            (22, "/CIDToGIDMap <</A (SECRETO)>> "),
            (24, "/ToUnicode (SECRETO) "),
            (25, "/Intent (SECRETO) "),
            (28, "/TR (SECRETO) "),
            (32, "/Range (SECRETO) "),
            (40, "/FontFile (SECRETO) "),
            (52, "/C (SECRETO) "),
            (52, "/Border [0 0 0 [(SECRETO)]] "),
            (52, "/Dest [3 0 R (SECRETO)] "),
            (54, "/D (SECRETO) "),
            (11, "/ColorSpace <</Cs (SECRETO)>> /Inventada /Cs "),
        ] {
            let (_, hecho, dudas) = exportada(&con(numero, mas));
            assert!(!hecho.contains("SECRETO"), "{numero} {mas}\n{hecho}");
            assert_eq!(dudas, i32::from(numero != 11), "{numero} {mas}\n{hecho}");
        }
    }

    #[test]
    fn el_texto_con_formato_da_dudas_si_no_hay_del_otro() {
        for (mas, espera) in [
            ("/RC (<p>SECRETO</p>) ", 0),
            ("/Contents () /RC (<p>SECRETO</p>) ", 1),
            ("/Contents null /RC (<p>SECRETO</p>) ", 1),
            ("/Contents null /RC 5 0 R ", 1),
            ("/Contents null /RC (<p a='SECRETO'> </p>) ", 0),
        ] {
            let pdf = String::from_utf8(con(52, mas)).unwrap();
            let pdf = if mas.contains("Contents") {
                pdf.replace("/Contents (nota)", &" ".repeat("/Contents (nota)".len()))
            } else {
                pdf
            };
            let (_, hecho, dudas) = exportada(pdf.as_bytes());
            assert!(!hecho.contains("SECRETO"), "{mas}\n{hecho}");
            assert_eq!(dudas, espera, "{mas}\n{hecho}");
        }
    }

    #[test]
    fn se_nota_lo_que_quede_fuera_de_la_tabla_en_cualquier_objeto() {
        let (salida, dicho, _) = exportada(&con(0, ""));
        assert!(Tabla::de(&salida).solo_lo_conocido(), "{dicho}");
        // Los que guardan a los demás no los escribe este motor.
        let de_lopdf = |objeto: &Object| matches!(objeto.type_name(), Ok(b"ObjStm" | b"XRef"));
        let mut vistos = 0;
        for (&id, objeto) in &salida.objects {
            if diccionario(objeto).is_none() || de_lopdf(objeto) {
                continue;
            }
            let mut otra = salida.clone();
            let de = diccionario_mut(otra.objects.get_mut(&id).unwrap()).unwrap();
            de.set("Inventada", 1);
            assert!(!Tabla::de(&otra).solo_lo_conocido(), "{objeto:?}");
            vistos += 1;
        }
        assert!(vistos > 40, "{vistos}");
        let nota = salida.objects.iter().find(|(_, objeto)| {
            let nota = objeto.as_dict().ok();
            nota.is_some_and(|nota| nombre(&salida, nota, b"Subtype") == Some(b"Stamp"))
        });
        let mut con_campo = salida.clone();
        let nota = con_campo.get_dictionary_mut(*nota.unwrap().0).unwrap();
        *nota = lopdf::dictionary! { "Subtype" => "Widget" };
        assert!(!Tabla::de(&con_campo).solo_lo_conocido());
    }
}
