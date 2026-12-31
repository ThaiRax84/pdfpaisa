//! Dónde busca cada visor los recursos que nombra un contenido. Cuando a un contenido le faltan,
//! Chrome, Firefox y nuestro dibujo no miran en los mismos lugares, y lo que uno encuentra otro no lo
//! muestra. De aquí sale todo lo que depende de eso: qué recursos se conservan, qué se revisa al final
//! y qué glifos quedan en cada letra.

use crate::lectura::{diccionario, hijo, lista, nombre, resolver};
use crate::limpieza::se_dibuja;
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::array;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::ptr;
use std::rc::Rc;

pub const CATEGORIAS: [&[u8]; 7] = [
    b"ColorSpace",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];
pub const COLORES: usize = 0;
pub const ESTADOS: usize = 1;
pub const LETRAS: usize = 2;
pub const TRAMAS: usize = 3;
pub const PROPIEDADES: usize = 4;
pub const SOMBRAS: usize = 5;
pub const FORMAS: usize = 6;

/// Los nombres de unos recursos que llevan a algo, por categoría; `None` si no la traen.
pub type Nombrados = [Option<BTreeSet<Vec<u8>>>; CATEGORIAS.len()];

/// Los recursos que tenía cada dueño en su archivo: hojas, formas, tramas y letras. A los de una hoja
/// les siguen los de cada uno de sus padres.
pub type Habia = HashMap<ObjectId, Vec<Rc<Nombrados>>>;

const CHROME: usize = 0;
const FIREFOX: usize = 1;
/// El que hace las miniaturas: lo que la persona ve antes de descargar.
pub const NUESTRO: usize = 2;
const VISORES: usize = 3;

/// Cuáles de los visores.
pub type Quienes = [bool; VISORES];
pub const TODOS: Quienes = [true; VISORES];
pub const SOLO_CHROME: Quienes = [true, false, false];
pub const SOLO_FIREFOX: Quienes = [false, true, false];
const SOLO_NUESTRO: Quienes = [false, false, true];

// Ningún visor los busca entre los recursos.
const DE_APARATO: [&[u8]; 7] = [
    b"CMYK",
    b"DeviceCMYK",
    b"DeviceGray",
    b"DeviceRGB",
    b"G",
    b"Pattern",
    b"RGB",
];
const COLORES_ANIDADOS: usize = 64;

/// Lo que nombra recursos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Clase {
    Forma,
    Apariencia,
    Mascara,
    Trama,
    Letra,
    Glifo,
    /// Una foto que dice en qué color está con un nombre.
    Foto,
    /// Lo demás que nombra un diccionario: se busca donde busca quien lo usa.
    Citado,
}

/// Unos recursos: cuáles son, entre los que ya se vieron, y qué categorías traen.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Capa {
    cual: usize,
    trae: [bool; CATEGORIAS.len()],
}

/// Los de la hoja que sea, mientras no importa cuál: casi nunca tienen lo que se busca en ellos, y así
/// lo que dibujan muchas hojas se recorre una sola vez.
const LOS_DE_LA_HOJA: Capa = Capa {
    cual: usize::MAX,
    trae: [true; CATEGORIAS.len()],
};

/// Los recursos en que se busca cada categoría. Si el nombre no está ahí, no se busca en otros.
type Manda = [Option<usize>; CATEGORIAS.len()];

/// Dónde busca un visor lo que nombra un contenido.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Lugar {
    manda: Manda,
    /// Los suyos o, si no los trae, los que recibe.
    primeros: Option<Capa>,
    /// A cuáles vuelve Chrome por una categoría que no traen los suyos; en cuáles busca además una
    /// máscara, que son los de la hoja si no se usa desde una trama; y en cuáles, una foto.
    vuelve: Option<Capa>,
    de_mascaras: Option<Capa>,
    de_fotos: Option<Capa>,
}

// Se pregunta por uno cada vez que se dibuja algo: basta lo que casi siempre los distingue.
impl Hash for Lugar {
    fn hash<H: Hasher>(&self, suma: &mut H) {
        let cuales = [self.primeros, self.vuelve].map(|capa| capa.map(|capa| capa.cual));
        cuales.hash(suma);
    }
}

impl Lugar {
    /// La regla de cada visor: dónde busca algo de `clase` que se usa desde aquí y que trae los
    /// recursos `suyos`. Se comprobó con un PDF por cada caso en los tres.
    fn dentro(self, visor: usize, clase: Clase, suyos: Option<Capa>) -> Self {
        let en = |capas: &[Option<Capa>]| Self {
            manda: juntar(capas),
            primeros: capas.iter().copied().flatten().next(),
            ..self
        };
        match (visor, clase) {
            (CHROME, Clase::Trama) => Self {
                vuelve: None,
                de_mascaras: None,
                ..en(&[suyos])
            },
            (CHROME, Clase::Letra) => {
                let suyos = suyos.or(self.primeros);
                Self {
                    vuelve: suyos,
                    ..en(&[suyos])
                }
            }
            (CHROME, Clase::Mascara) => Self {
                vuelve: self.de_mascaras,
                ..en(&[suyos, self.de_mascaras])
            },
            (CHROME, Clase::Foto) => en(&[self.de_fotos]),
            (FIREFOX, Clase::Glifo) => self,
            (FIREFOX, Clase::Trama) => {
                let propia = juntar(&[suyos]);
                Self {
                    manda: array::from_fn(|una| propia[una].or(self.manda[una])),
                    primeros: suyos.or(self.primeros),
                    ..self
                }
            }
            (FIREFOX, Clase::Apariencia) | (NUESTRO, Clase::Trama) => en(&[suyos]),
            _ if suyos.is_none() => self,
            (CHROME, _) => en(&[suyos, self.vuelve]),
            _ => en(&[suyos]),
        }
    }
}

/// Para cada categoría, los primeros que la traen.
fn juntar(capas: &[Option<Capa>]) -> Manda {
    array::from_fn(|una| {
        let mut capas = capas.iter().flatten();
        capas.find(|capa| capa.trae[una]).map(|capa| capa.cual)
    })
}

/// Desde dónde busca cada visor; `None` en los que no llegan hasta ahí.
type Lugares = [Option<Lugar>; VISORES];

/// El número de unos `Lugares`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sitio(usize);

/// Algo que un nombre encuentra en unos recursos.
pub struct Hallazgo<'a> {
    pub quienes: Quienes,
    pub dueno: ObjectId,
    /// Si estaba en los de un padre de la hoja, que no salen.
    pub de_un_padre: bool,
    /// Falta si el archivo lo tenía y no salió.
    pub entrada: Option<&'a Object>,
}

struct Recursos<'a> {
    dueno: ObjectId,
    de_un_padre: bool,
    tiene: [Option<&'a Dictionary>; CATEGORIAS.len()],
    habia: Option<&'a Nombrados>,
}

impl<'a> Recursos<'a> {
    fn entrada(&self, categoria: usize, nombre: &[u8]) -> Option<Option<&'a Object>> {
        if let Some(entrada) = self.tiene[categoria].and_then(|una| una.get(nombre).ok()) {
            return Some(Some(entrada));
        }
        let habia = self.habia?[categoria].as_ref()?;
        habia.contains(nombre).then_some(None)
    }
}

pub struct Visores<'a> {
    documento: &'a Document,
    habia: &'a Habia,
    recursos: Vec<Recursos<'a>>,
    suyos: HashMap<ObjectId, Option<Capa>>,
    /// Lo que se buscó en los recursos de la hoja sin saber de cuál.
    por_buscar: [BTreeSet<Vec<u8>>; CATEGORIAS.len()],
    revisados: HashMap<(usize, Option<*const Dictionary>, Option<*const Nombrados>), bool>,
    sitios: Vec<Lugares>,
    numeros: HashMap<Lugares, Sitio>,
    usados: HashMap<(Sitio, Quienes, Clase, Option<ObjectId>), Sitio>,
}

impl<'a> Visores<'a> {
    pub fn de(documento: &'a Document, habia: &'a Habia) -> Self {
        Self {
            documento,
            habia,
            recursos: Vec::new(),
            suyos: HashMap::new(),
            por_buscar: Default::default(),
            revisados: HashMap::new(),
            sitios: Vec::new(),
            numeros: HashMap::new(),
            usados: HashMap::new(),
        }
    }

    /// Desde dónde busca lo que nombran los contenidos de una hoja. Lo que Chrome busque en ella desde
    /// otros contenidos queda para `otra_vez`.
    pub fn hoja(&mut self, hoja: ObjectId) -> Sitio {
        self.empezar(hoja, LOS_DE_LA_HOJA)
    }

    /// Lo mismo, y con lo que sí tiene de lo que quedó por buscar en las hojas; `None` si no tiene nada.
    /// Los sitios de antes dejan de valer.
    pub fn otra_vez(&mut self, hoja: ObjectId) -> Option<Sitio> {
        let suyos = self.suyos(hoja)?;
        let tiene_alguno = (0..CATEGORIAS.len()).any(|una| self.tiene_alguno(suyos.cual, una));
        tiene_alguno.then(|| {
            self.sitios.clear();
            self.numeros.clear();
            self.usados.clear();
            self.empezar(hoja, suyos)
        })
    }

    /// Si en esa categoría de unos recursos está algo de lo que quedó por buscar. Se averigua una vez
    /// para todas las hojas que los comparten.
    fn tiene_alguno(&mut self, cual: usize, una: usize) -> bool {
        if self.por_buscar[una].is_empty() {
            return false;
        }
        let Recursos { tiene, habia, .. } = &self.recursos[cual];
        let cuales = (una, tiene[una].map(ptr::from_ref), habia.map(ptr::from_ref));
        *self.revisados.entry(cuales).or_insert_with(|| {
            let quedan = tiene[una].into_iter().flat_map(Dictionary::iter);
            let habia = habia.and_then(|habia| habia[una].as_ref());
            let mut nombres = quedan
                .map(|(nombre, _)| nombre)
                .chain(habia.into_iter().flatten());
            nombres.any(|nombre| self.por_buscar[una].contains(nombre))
        })
    }

    fn empezar(&mut self, hoja: ObjectId, los_de_la_hoja: Capa) -> Sitio {
        let suyos = self.suyos(hoja);
        let habia = self.habia.get(&hoja).map_or(&[][..], Vec::as_slice);
        let mut capas = vec![suyos];
        for padre in habia.iter().skip(1) {
            capas.push(Some(self.poner(Recursos {
                dueno: hoja,
                de_un_padre: true,
                tiene: Default::default(),
                habia: Some(padre),
            })));
        }
        let lugar = Lugar {
            manda: juntar(&[suyos]),
            primeros: suyos,
            vuelve: Some(los_de_la_hoja),
            de_mascaras: Some(los_de_la_hoja),
            de_fotos: Some(los_de_la_hoja),
        };
        // Firefox junta los de la hoja con los de todos sus padres.
        let con_los_padres = Lugar {
            manda: juntar(&capas),
            ..lugar
        };
        self.sitios.push([lugar, con_los_padres, lugar].map(Some));
        Sitio(self.sitios.len() - 1)
    }

    /// Desde dónde busca algo que ninguna hoja usa y que trae sus recursos.
    pub fn suelto(&mut self, dueno: ObjectId) -> Sitio {
        let suyos = self.suyos(dueno);
        let lugar = Lugar::default().dentro(NUESTRO, Clase::Forma, suyos);
        self.numerar([Some(lugar); VISORES])
    }

    /// Si ya se buscó en los recursos de `dueno`.
    pub fn conoce(&self, dueno: ObjectId) -> bool {
        self.suyos.contains_key(&dueno)
    }

    /// Desde dónde busca lo que nombra algo que se usa en `sitio` y que solo hallaron `quienes`.
    pub fn dentro(
        &mut self,
        sitio: Sitio,
        quienes: Quienes,
        clase: Clase,
        de: Option<ObjectId>,
    ) -> Sitio {
        let uso = (sitio, quienes, clase, de);
        if let Some(&sitio) = self.usados.get(&uso) {
            return sitio;
        }
        let suyos = de.and_then(|de| self.suyos(de));
        let lugares = self.sitios[sitio.0];
        let dentro = self.numerar(array::from_fn(|visor| {
            let lugar = lugares[visor].filter(|_| quienes[visor])?;
            Some(lugar.dentro(visor, clase, suyos))
        }));
        self.usados.insert(uso, dentro);
        dentro
    }

    /// Desde dónde se busca un nombre citado por algo que se usa en `sitio` y que solo hallaron
    /// `quienes`; `None` si ninguno de ellos lo busca.
    pub fn citado(&mut self, sitio: Sitio, quienes: Quienes, cita: &Cita) -> Option<Sitio> {
        let quienes = array::from_fn(|visor| quienes[visor] && cita.quienes[visor]);
        quienes
            .contains(&true)
            .then(|| self.dentro(sitio, quienes, cita.clase, None))
    }

    /// Lo que encuentra cada visor que busca `nombre` desde `sitio`.
    pub fn hallar(&mut self, sitio: Sitio, categoria: usize, nombre: &[u8]) -> Vec<Hallazgo<'a>> {
        let lugares = &self.sitios[sitio.0];
        let manda: [_; VISORES] = array::from_fn(|visor| lugares[visor].as_ref()?.manda[categoria]);
        let mut hallazgos = Vec::new();
        for (visor, cual) in manda.iter().enumerate() {
            let Some(cual) = cual.filter(|_| !manda[..visor].contains(cual)) else {
                continue;
            };
            if cual == LOS_DE_LA_HOJA.cual {
                if !self.por_buscar[categoria].contains(nombre) {
                    self.por_buscar[categoria].insert(nombre.to_vec());
                }
                continue;
            }
            let recursos = &self.recursos[cual];
            if let Some(entrada) = recursos.entrada(categoria, nombre) {
                hallazgos.push(Hallazgo {
                    quienes: manda.map(|otro| otro == Some(cual)),
                    dueno: recursos.dueno,
                    de_un_padre: recursos.de_un_padre,
                    entrada,
                });
            }
        }
        hallazgos
    }

    /// De quién son los primeros recursos en que se busca desde `sitio`.
    pub fn primeros(&self, sitio: Sitio) -> impl Iterator<Item = ObjectId> {
        let lugares = self.sitios[sitio.0].iter().flatten();
        lugares.filter_map(|lugar| Some(self.recursos.get(lugar.primeros?.cual)?.dueno))
    }

    fn numerar(&mut self, lugares: Lugares) -> Sitio {
        *self.numeros.entry(lugares).or_insert_with(|| {
            self.sitios.push(lugares);
            Sitio(self.sitios.len() - 1)
        })
    }

    /// Los recursos que trae `dueno`. Si no son un diccionario es como si no los trajera.
    fn suyos(&mut self, dueno: ObjectId) -> Option<Capa> {
        if let Some(&suyos) = self.suyos.get(&dueno) {
            return suyos;
        }
        let de = self.documento.objects.get(&dueno).and_then(diccionario);
        let tiene = de.and_then(|de| hijo(self.documento, de, b"Resources"));
        let habia = self.habia.get(&dueno).and_then(|habia| habia.first());
        let habia = habia.filter(|habia| habia.iter().any(Option::is_some));
        let suyos = (tiene.is_some() || habia.is_some()).then(|| {
            self.poner(Recursos {
                dueno,
                de_un_padre: false,
                tiene: CATEGORIAS.map(|una| hijo(self.documento, tiene?, una)),
                habia: habia.map(Rc::as_ref),
            })
        });
        self.suyos.insert(dueno, suyos);
        suyos
    }

    fn poner(&mut self, recursos: Recursos<'a>) -> Capa {
        let habia = |una: usize| recursos.habia.is_some_and(|habia| habia[una].is_some());
        let capa = Capa {
            cual: self.recursos.len(),
            trae: array::from_fn(|una| recursos.tiene[una].is_some() || habia(una)),
        };
        self.recursos.push(recursos);
        capa
    }
}

/// Los recursos de `dueno` que llevan a algo.
pub fn nombrados(documento: &Document, dueno: &Dictionary) -> Nombrados {
    let recursos = hijo(documento, dueno, b"Resources");
    array::from_fn(|una| {
        let suyos = hijo(documento, recursos?, CATEGORIAS[una])?;
        let nombres = suyos.iter().map(|(nombre, _)| nombre);
        let utiles = nombres.filter(|nombre| lleva_a_algo(documento, suyos, una, nombre));
        Some(utiles.cloned().collect())
    })
}

/// De las propiedades basta el nombre: lo que no salió de ellas no se dibuja.
pub fn lleva_a_algo(
    documento: &Document,
    de: &Dictionary,
    categoria: usize,
    nombre: &[u8],
) -> bool {
    de.get(nombre)
        .is_ok_and(|entrada| categoria == PROPIEDADES || !resolver(documento, entrada).is_null())
}

/// Lo que se dibuja al usar una entrada de unos recursos: ella misma, si es una forma, una trama o una
/// letra, o las máscaras y la letra que pone un estado gráfico, que también puede traer una trama.
pub fn dibujados(documento: &Document, entrada: &Object) -> Vec<(Clase, ObjectId)> {
    match documento.dereference(entrada) {
        Ok((Some(id), Object::Stream(flujo))) if se_dibuja(documento, flujo) => {
            let es_trama = flujo.dict.has(b"PatternType");
            vec![(if es_trama { Clase::Trama } else { Clase::Forma }, id)]
        }
        Ok((id, Object::Dictionary(de))) => {
            let letra = id.filter(|_| de.has(b"CharProcs"));
            let mut dibujados: Vec<_> = letra.map(|id| (Clase::Letra, id)).into_iter().collect();
            for estado in [Some(de), hijo(documento, de, b"ExtGState")]
                .into_iter()
                .flatten()
            {
                let grupo = hijo(documento, estado, b"SMask")
                    .and_then(|mascara| mascara.get(b"G").and_then(Object::as_reference).ok());
                let letra = lista(documento, estado, b"Font").first();
                let letra = letra.and_then(|letra| letra.as_reference().ok());
                dibujados.extend(grupo.map(|id| (Clase::Mascara, id)));
                dibujados.extend(letra.map(|id| (Clase::Letra, id)));
            }
            dibujados
        }
        _ => Vec::new(),
    }
}

/// Un nombre que está en un diccionario y no en un contenido.
pub struct Cita<'a> {
    /// Los visores que lo buscan.
    pub quienes: Quienes,
    pub clase: Clase,
    pub categoria: usize,
    pub nombre: &'a [u8],
}

/// Los nombres que hay que buscar para usar una entrada de unos recursos. Son todos los lugares en que
/// Firefox y nuestro dibujo lo hacen según su código, y Chrome según un PDF por cada uno.
pub fn citados<'a>(
    documento: &'a Document,
    categoria: usize,
    entrada: &'a Object,
) -> Vec<Cita<'a>> {
    let objeto = resolver(documento, entrada);
    if categoria == COLORES {
        return de_firefox(COLORES, base_de(documento, objeto)).collect();
    }
    let Some(de) = diccionario(objeto) else {
        return Vec::new();
    };
    match categoria {
        SOMBRAS => de_firefox(COLORES, color_de_sombra(documento, de)).collect(),
        TRAMAS => {
            let sombra = hijo(documento, de, b"Shading");
            let color = sombra.and_then(|sombra| color_de_sombra(documento, sombra));
            de_firefox(COLORES, color).collect()
        }
        FORMAS if nombre(documento, de, b"Subtype") == Some(b"Form") => de_una_forma(documento, de),
        FORMAS => de_una_foto(documento, de),
        ESTADOS => {
            let mascara = hijo(documento, de, b"SMask").and_then(|una| hijo(documento, una, b"G"));
            let mut citas = mascara.map_or_else(Vec::new, |una| de_una_forma(documento, una));
            let letra = lista(documento, de, b"Font").first();
            let letra = letra.and_then(|letra| resolver(documento, letra).as_name().ok());
            citas.extend(letra.map(|nombre| Cita {
                quienes: SOLO_CHROME,
                clase: Clase::Citado,
                categoria: LETRAS,
                nombre,
            }));
            citas
        }
        _ => Vec::new(),
    }
}

fn de_firefox(categoria: usize, nombre: Option<&[u8]>) -> impl Iterator<Item = Cita<'_>> {
    nombre.into_iter().map(move |nombre| Cita {
        quienes: SOLO_FIREFOX,
        clase: Clase::Citado,
        categoria,
        nombre,
    })
}

/// La capa de una forma y el color de su grupo.
fn de_una_forma<'a>(documento: &'a Document, forma: &'a Dictionary) -> Vec<Cita<'a>> {
    let grupo = hijo(documento, forma, b"Group");
    let grupo = grupo.filter(|de| nombre(documento, de, b"S") == Some(b"Transparency"));
    let color = grupo.and_then(|de| base_de(documento, de.get(b"CS").ok()?));
    let capa = nombre(documento, forma, b"OC");
    de_firefox(COLORES, color)
        .chain(de_firefox(PROPIEDADES, capa))
        .collect()
}

/// La capa de una foto y su color, que Chrome también busca si va solo en una lista. Nuestro dibujo
/// mira antes la clave que se usa en las que van dentro de un contenido.
fn de_una_foto<'a>(documento: &'a Document, foto: &'a Dictionary) -> Vec<Cita<'a>> {
    let color = |clave: &[u8]| Some(resolver(documento, foto.get(clave).ok()?));
    let nuestro = color(b"CS").filter(|color| !color.is_null());
    let nuestro = con_nombre(nuestro.or_else(|| color(b"ColorSpace")));
    let mut suyo = color(b"ColorSpace");
    for _ in 0..COLORES_ANIDADOS {
        let Some(Object::Array(partes)) = suyo else {
            break;
        };
        let [solo] = partes.as_slice() else {
            break;
        };
        suyo = Some(resolver(documento, solo));
    }
    let suyo = con_nombre(suyo);
    // Si es el mismo nombre se busca junto, para saber si los dos encuentran lo mismo.
    let iguales = nuestro == suyo;
    let de_chrome = [true, false, iguales];
    let colores = [
        (de_chrome, suyo),
        (SOLO_NUESTRO, nuestro.filter(|_| !iguales)),
    ];
    let colores = colores.into_iter().filter_map(|(quienes, nombre)| {
        Some(Cita {
            quienes,
            clase: Clase::Foto,
            categoria: COLORES,
            nombre: nombre?,
        })
    });
    colores
        .chain(de_firefox(PROPIEDADES, nombre(documento, foto, b"OC")))
        .collect()
}

fn color_de_sombra<'a>(documento: &'a Document, sombra: &'a Dictionary) -> Option<&'a [u8]> {
    let color = |clave: &[u8]| sombra.get(clave).ok().filter(|color| !color.is_null());
    base_de(documento, color(b"CS").or_else(|| color(b"ColorSpace"))?)
}

/// El nombre en que acaba un color al seguir aquel en que se apoya.
fn base_de<'a>(documento: &'a Document, color: &'a Object) -> Option<&'a [u8]> {
    let mut espacio = resolver(documento, color);
    for _ in 0..COLORES_ANIDADOS {
        let Object::Array(partes) = espacio else {
            break;
        };
        let parte = |cual: usize| Some(resolver(documento, partes.get(cual)?));
        espacio = match parte(0)?.as_name().ok()? {
            b"I" | b"Indexed" | b"Pattern" => parte(1)?,
            b"DeviceN" | b"Separation" => parte(2)?,
            // El de repuesto, por si su perfil no sirve.
            b"ICCBased" => resolver(documento, diccionario(parte(1)?)?.get(b"Alternate").ok()?),
            _ => return None,
        };
    }
    con_nombre(Some(espacio))
}

fn con_nombre(color: Option<&Object>) -> Option<&[u8]> {
    let nombre = color?.as_name().ok()?;
    (!DE_APARATO.contains(&nombre)).then_some(nombre)
}
