use crate::contenido::{categoria_de, operaciones, por_limpiar};
use crate::lectura::{completo, diccionario, hijo, nombre, resolver};
use crate::limpieza::{apariencias, diccionario_mut};
use crate::palabras::{es_operador, es_regular, sin_escapes};
use crate::visores::{
    CATEGORIAS, COLORES, Clase, FORMAS, Habia, Hallazgo, NUESTRO, Nombrados, PROPIEDADES, Quienes,
    SOLO_CHROME, SOMBRAS, Sitio, TODOS, TRAMAS, Visores, dibujados, lleva_a_algo,
};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

// Se usan sin que el contenido los nombre.
const ESPACIOS_IMPLICITOS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];
// No se buscan entre los recursos.
const DE_APARATO: [&[u8]; 7] = [
    b"CMYK",
    b"DeviceCMYK",
    b"DeviceGray",
    b"DeviceRGB",
    b"G",
    b"Pattern",
    b"RGB",
];
const COLORES_ANIDADOS: usize = 8;
// Lo mismo se mira otra vez desde cada hoja que lo usa: sin tope, un archivo chico pediría horas.
const TOPE_DE_NOMBRES: usize = 1 << 22;

/// Los nombres que se piden de cada categoría de unos recursos.
type Pedidos = [BTreeSet<Vec<u8>>; CATEGORIAS.len()];

/// Con qué categoría usa cada nombre un contenido.
#[derive(Default)]
struct Usos {
    de: Pedidos,
    /// Los colores de las fotos que van dentro.
    en_fotos: BTreeSet<Vec<u8>>,
}

/// Lo que hay que saber de un contenido.
#[derive(Default)]
pub struct Lectura {
    /// Los nombres que usa y con cuáles categorías parece, un bit por cada una.
    nombres: Rc<BTreeMap<Vec<u8>, u8>>,
    /// Si puede haber algo que limpiarle dentro.
    pub por_limpiar: bool,
}

/// Lo que dice cada flujo de contenido; `None` si no se pudo leer.
pub type Lecturas = HashMap<ObjectId, Option<Lectura>>;

/// Lo que se decidió de los recursos de un documento.
#[derive(Default)]
pub struct Recorte {
    pub lecturas: Lecturas,
    /// Los que se quedaron con todos sus recursos porque algo que los usa no se pudo leer.
    pub ilegibles: HashSet<ObjectId>,
    /// Lo que algún visor encuentra en los recursos de cada dueño.
    pedidos: HashMap<ObjectId, Pedidos>,
    /// Los contenidos en que otro visor encuentra algo que nuestro dibujo no muestra o que no sale.
    distintos: HashSet<ObjectId>,
}

/// Un diccionario de recursos compartido alcanza imágenes y letras de páginas que no salen: a cada
/// dueño le queda una copia de solo lo que algún visor encuentra ahí.
pub fn recortar(documento: &mut Document, paginas: &[ObjectId], habia: &Habia) -> Recorte {
    let duenos = con_recursos_propios(documento);
    let mut recorte = Busqueda::de(documento, habia).todo(paginas, &duenos);
    let ninguno = Pedidos::default();
    let hojas = paginas.iter().map(|&hoja| (hoja, true));
    for (dueno, es_hoja) in hojas.chain(duenos.into_iter().map(|dueno| (dueno, false))) {
        let de = documento.objects.get(&dueno).and_then(diccionario);
        let Some(recursos) = de.and_then(|de| hijo(documento, de, b"Resources")) else {
            recorte.ilegibles.remove(&dueno);
            continue;
        };
        let completos = recorte.ilegibles.contains(&dueno);
        let pedidos = recorte.pedidos.get(&dueno).unwrap_or(&ninguno);
        let elegidos = elegir(
            documento,
            recursos,
            (!completos).then_some(pedidos),
            es_hoja,
        );
        if elegidos.is_empty() {
            recorte.ilegibles.remove(&dueno);
        }
        if let Some(de) = documento.objects.get_mut(&dueno).and_then(diccionario_mut) {
            de.set("Resources", elegidos);
        }
    }
    recorte
}

impl Recorte {
    /// Si a algo de lo que sale le falta lo que un visor encontraba en su archivo, o si lo que se ve
    /// depende del visor. Se mira al final, sin confiar en lo que lo copió ni en lo que lo limpió.
    pub fn deja_dudas(&self, documento: &Document, habia: &Habia) -> bool {
        let vive = |id: &ObjectId| documento.objects.contains_key(id);
        self.distintos.iter().any(vive)
            || self.pedidos.iter().any(|(dueno, pedidos)| {
                let habia = habia.get(dueno).and_then(|habia| habia.first());
                habia.is_some_and(|habia| le_falta(documento, *dueno, habia, pedidos))
            })
    }
}

/// Si en los recursos de `dueno` ya no está algo de lo pedido que `habia`.
fn le_falta(documento: &Document, dueno: ObjectId, habia: &Nombrados, pedidos: &Pedidos) -> bool {
    let Some(de) = documento.objects.get(&dueno).and_then(diccionario) else {
        return false;
    };
    let recursos = hijo(documento, de, b"Resources");
    (0..CATEGORIAS.len()).any(|una| {
        let Some(habia) = &habia[una] else {
            return false;
        };
        let quedan = recursos.and_then(|de| hijo(documento, de, CATEGORIAS[una]));
        let mut pedidos = pedidos[una].iter().filter(|uno| habia.contains(*uno));
        pedidos.any(|uno| !quedan.is_some_and(|de| lleva_a_algo(documento, de, una, uno)))
    })
}

/// Recorre lo que se dibuja en cada hoja y anota de qué recursos sale cada nombre en cada visor.
struct Busqueda<'a> {
    documento: &'a Document,
    visores: Visores<'a>,
    recorte: Recorte,
    /// Solo se averigua cuando hace falta; `None` si el contenido no se entiende.
    usos: HashMap<ObjectId, Option<Usos>>,
    vistos: HashSet<(ObjectId, Sitio)>,
    pendientes: Vec<(ObjectId, Sitio)>,
    /// Los colores que un contenido usa porque los nombra otra entrada.
    citados: HashSet<(ObjectId, &'a [u8], Sitio)>,
    por_citar: Vec<(ObjectId, &'a [u8], Sitio)>,
    mirados: usize,
}

impl<'a> Busqueda<'a> {
    fn de(documento: &'a Document, habia: &'a Habia) -> Self {
        Self {
            documento,
            visores: Visores::de(documento, habia),
            recorte: Recorte::default(),
            usos: HashMap::new(),
            vistos: HashSet::new(),
            pendientes: Vec::new(),
            citados: HashSet::new(),
            por_citar: Vec::new(),
            mirados: 0,
        }
    }

    fn todo(mut self, paginas: &[ObjectId], duenos: &[ObjectId]) -> Recorte {
        for &pagina in paginas {
            let sitio = self.visores.hoja(pagina);
            self.hoja(pagina, sitio);
        }
        for &pagina in paginas {
            if let Some(sitio) = self.visores.otra_vez(pagina) {
                self.vistos.clear();
                self.citados.clear();
                self.hoja(pagina, sitio);
            }
        }
        // Lo que ninguna hoja dibuja también puede salir: se queda con lo que nombra de los suyos.
        for &dueno in duenos {
            if !self.visores.conoce(dueno) {
                let sitio = self.visores.suelto(dueno);
                match self.documento.objects.get(&dueno) {
                    Some(Object::Dictionary(_)) => self.escribir(sitio, TODOS, dueno),
                    _ => self.pendientes.push((dueno, sitio)),
                }
                self.seguir();
            }
        }
        if self.mirados > TOPE_DE_NOMBRES {
            let todos = paginas.iter().chain(duenos).copied();
            self.recorte.ilegibles.extend(todos);
            self.recorte.distintos.extend(paginas);
        }
        self.recorte
    }

    fn hoja(&mut self, pagina: ObjectId, sitio: Sitio) {
        self.pendientes.push((pagina, sitio));
        for apariencia in apariencias(self.documento, pagina) {
            self.dibujar(sitio, TODOS, Clase::Apariencia, apariencia);
        }
        self.seguir();
    }

    fn seguir(&mut self) {
        while let Some((contenido, sitio)) = self.pendientes.pop() {
            if self.mirados <= TOPE_DE_NOMBRES && self.vistos.insert((contenido, sitio)) {
                self.mirar(contenido, sitio);
            }
            while let Some((contenido, color, sitio)) = self.por_citar.pop() {
                if self.citados.insert((contenido, color, sitio)) {
                    let hallazgos = self.visores.hallar(sitio, COLORES, color);
                    let nuestra = nuestra(&hallazgos);
                    self.anotar(contenido, sitio, (COLORES, color), hallazgos, nuestra);
                }
            }
        }
    }

    fn dibujar(&mut self, sitio: Sitio, quienes: Quienes, clase: Clase, contenido: ObjectId) {
        let sitio = self.visores.dentro(sitio, quienes, clase, Some(contenido));
        self.pendientes.push((contenido, sitio));
    }

    /// Los glifos que nadie escribe ya no están en la letra.
    fn escribir(&mut self, sitio: Sitio, quienes: Quienes, letra: ObjectId) {
        let de = self.documento.get_dictionary(letra).ok();
        let glifos = de.and_then(|de| hijo(self.documento, de, b"CharProcs"));
        let glifos = glifos.into_iter().flat_map(Dictionary::iter);
        let clase = Clase::Letra;
        let sitio = self.visores.dentro(sitio, quienes, clase, Some(letra));
        for glifo in glifos.filter_map(|(_, glifo)| glifo.as_reference().ok()) {
            self.dibujar(sitio, quienes, Clase::Glifo, glifo);
        }
    }

    fn mirar(&mut self, contenido: ObjectId, sitio: Sitio) {
        for parte in partes(self.documento, contenido) {
            let lectura = self.recorte.lecturas.entry(parte);
            let lectura = lectura.or_insert_with(|| leer(self.documento, parte));
            let Some(lectura) = lectura else {
                self.recorte.ilegibles.extend(self.visores.primeros(sitio));
                continue;
            };
            let nombres = lectura.nombres.clone();
            let trae_fotos = lectura.por_limpiar;
            self.mirados += nombres.len() + 1;
            for (nombre, &parecen) in nombres.iter() {
                for categoria in 0..CATEGORIAS.len() {
                    let parece = parecen & 1 << categoria != 0;
                    self.buscar(contenido, sitio, (categoria, nombre), parece);
                }
                if trae_fotos && parecen & 1 << COLORES != 0 {
                    self.buscar_en_la_hoja(contenido, sitio, nombre);
                }
            }
        }
        for espacio in ESPACIOS_IMPLICITOS {
            self.buscar(contenido, sitio, (COLORES, espacio), false);
        }
    }

    /// Lo que encuentra nuestro dibujo se queda aunque el nombre solo esté en un texto: así nunca falta
    /// uno que sí se usa. Lo que solo encuentra otro visor, nada más si de veras se usa.
    fn buscar(
        &mut self,
        contenido: ObjectId,
        sitio: Sitio,
        (categoria, nombre): (usize, &[u8]),
        parece: bool,
    ) {
        let mut hallazgos = self.visores.hallar(sitio, categoria, nombre);
        let solo_de_otro = |uno: &Hallazgo| !uno.quienes[NUESTRO];
        if hallazgos.iter().any(solo_de_otro)
            && !(parece && self.usa(contenido, |usos| usos.de[categoria].contains(nombre)))
        {
            hallazgos.retain(|uno| !solo_de_otro(uno));
        }
        let nuestra = nuestra(&hallazgos);
        self.anotar(contenido, sitio, (categoria, nombre), hallazgos, nuestra);
    }

    /// El color de una foto que va dentro de un contenido, Chrome lo busca como cualquiera y, si no,
    /// como el de las que van aparte.
    fn buscar_en_la_hoja(&mut self, contenido: ObjectId, sitio: Sitio, nombre: &[u8]) {
        let de_foto = self.visores.dentro(sitio, SOLO_CHROME, Clase::Foto, None);
        let hallazgos = self.visores.hallar(de_foto, COLORES, nombre);
        if !hallazgos.is_empty() && self.usa(contenido, |usos| usos.en_fotos.contains(nombre)) {
            let nuestra = nuestra(&self.visores.hallar(sitio, COLORES, nombre));
            self.anotar(contenido, de_foto, (COLORES, nombre), hallazgos, nuestra);
        }
    }

    fn anotar(
        &mut self,
        contenido: ObjectId,
        sitio: Sitio,
        (categoria, nombre): (usize, &[u8]),
        hallazgos: Vec<Hallazgo<'a>>,
        nuestra: Option<Option<&'a Object>>,
    ) {
        for uno in hallazgos {
            if uno.de_un_padre || nuestra != Some(uno.entrada) {
                self.recorte.distintos.insert(contenido);
            }
            if uno.de_un_padre {
                continue;
            }
            let pedidos = &mut self.recorte.pedidos.entry(uno.dueno).or_default()[categoria];
            if !pedidos.contains(nombre) {
                pedidos.insert(nombre.to_vec());
            }
            if let Some(entrada) = uno.entrada {
                self.usar(contenido, sitio, uno.quienes, (categoria, entrada));
            }
        }
    }

    /// Sigue lo que dibuja una entrada y el color que nombra.
    fn usar(
        &mut self,
        contenido: ObjectId,
        sitio: Sitio,
        quienes: Quienes,
        (categoria, entrada): (usize, &'a Object),
    ) {
        for (clase, id) in dibujados(self.documento, entrada) {
            match clase {
                Clase::Letra => self.escribir(sitio, quienes, id),
                _ => self.dibujar(sitio, quienes, clase, id),
            }
        }
        if let Some((clase, color)) = color_citado(self.documento, categoria, entrada) {
            let sitio = self.visores.dentro(sitio, quienes, clase, None);
            self.por_citar.push((contenido, color, sitio));
        }
    }

    fn usa(&mut self, contenido: ObjectId, como: impl Fn(&Usos) -> bool) -> bool {
        let usos = self.usos.entry(contenido);
        let usos = usos.or_insert_with(|| usos_en(self.documento, contenido));
        usos.as_ref().is_none_or(como)
    }
}

/// Lo que encuentra nuestro dibujo.
fn nuestra<'a>(hallazgos: &[Hallazgo<'a>]) -> Option<Option<&'a Object>> {
    let nuestro = hallazgos.iter().find(|uno| uno.quienes[NUESTRO]);
    nuestro.map(|uno| uno.entrada)
}

/// Formas, tramas, apariencias y letras Type3 que traen su propio diccionario de recursos.
fn con_recursos_propios(documento: &Document) -> Vec<ObjectId> {
    documento
        .objects
        .iter()
        .filter(|(_, objeto)| match objeto {
            Object::Stream(flujo) => flujo.dict.has(b"Resources"),
            Object::Dictionary(fuente) => {
                fuente.has(b"Resources") && nombre(documento, fuente, b"Subtype") == Some(b"Type3")
            }
            _ => false,
        })
        .map(|(&id, _)| id)
        .collect()
}

/// Los recursos con solo los `pedidos`, o todos si no se sabe cuáles son.
fn elegir(
    documento: &Document,
    recursos: &Dictionary,
    pedidos: Option<&Pedidos>,
    es_hoja: bool,
) -> Dictionary {
    let mut elegidos = Dictionary::new();
    if let Ok(conjuntos) = recursos.get(b"ProcSet") {
        elegidos.set("ProcSet", conjuntos.clone());
    }
    for (una, categoria) in CATEGORIAS.into_iter().enumerate() {
        let Some(todos) = hijo(documento, recursos, categoria) else {
            // Si no lleva a ningún objeto se deja así, para que se note que falta.
            if let Ok(&Object::Reference(suelta)) = recursos.get(categoria)
                && !documento.objects.contains_key(&suelta)
            {
                elegidos.set(categoria, suelta);
            }
            continue;
        };
        let suyos: Dictionary = match pedidos {
            Some(pedidos) => pedidos[una]
                .iter()
                .filter_map(|uno| Some((uno.clone(), todos.get(uno).ok()?.clone())))
                .collect(),
            None => todos.clone(),
        };
        // Sin la categoría, Chrome buscaría en la hoja lo que antes no encontraba.
        if !suyos.is_empty() || !es_hoja {
            elegidos.set(categoria, suyos);
        }
    }
    elegidos
}

/// El color que una entrada nombra sin pasar por el contenido: el de una foto, o aquel en que se apoya
/// otro color, una sombra o una trama de sombra.
fn color_citado<'a>(
    documento: &'a Document,
    categoria: usize,
    entrada: &'a Object,
) -> Option<(Clase, &'a [u8])> {
    let objeto = resolver(documento, entrada);
    let color_de = |de: &'a Dictionary| Some(resolver(documento, de.get(b"ColorSpace").ok()?));
    let mut espacio = match categoria {
        COLORES => objeto,
        SOMBRAS => color_de(diccionario(objeto)?)?,
        TRAMAS => color_de(hijo(documento, diccionario(objeto)?, b"Shading")?)?,
        FORMAS => {
            let color = color_de(&objeto.as_stream().ok()?.dict)?.as_name().ok()?;
            return (!DE_APARATO.contains(&color)).then_some((Clase::Foto, color));
        }
        _ => return None,
    };
    for _ in 0..COLORES_ANIDADOS {
        let Object::Array(partes) = espacio else {
            break;
        };
        let base = match partes.first()?.as_name().ok()? {
            b"I" | b"Indexed" | b"Pattern" => 1,
            b"DeviceN" | b"Separation" => 2,
            _ => return None,
        };
        espacio = resolver(documento, partes.get(base)?);
    }
    let color = espacio.as_name().ok()?;
    (!DE_APARATO.contains(&color)).then_some((Clase::Color, color))
}

/// Los flujos de un contenido: los de una hoja pueden ser varios.
pub fn partes(documento: &Document, contenido: ObjectId) -> Vec<ObjectId> {
    match documento.objects.get(&contenido) {
        Some(Object::Dictionary(_)) => documento.get_page_contents(contenido),
        _ => vec![contenido],
    }
}

/// Un contenido entero; `None` si alguna de sus partes no se puede leer.
pub fn entero(documento: &Document, contenido: ObjectId) -> Option<Vec<u8>> {
    let mut entero = Vec::new();
    for parte in partes(documento, contenido) {
        if let Ok(Object::Stream(flujo)) = documento.get_object(parte) {
            entero.extend_from_slice(&completo(documento, flujo)?);
            entero.push(b'\n');
        }
    }
    Some(entero)
}

pub fn leer(documento: &Document, id: ObjectId) -> Option<Lectura> {
    let Ok(Object::Stream(flujo)) = documento.get_object(id) else {
        return Some(Lectura::default());
    };
    let contenido = completo(documento, flujo)?;
    Some(Lectura {
        nombres: Rc::new(nombres_en(&contenido)),
        por_limpiar: por_limpiar(&contenido),
    })
}

fn usos_en(documento: &Document, contenido: ObjectId) -> Option<Usos> {
    let mut usos = Usos::default();
    operaciones(&entero(documento, contenido)?, |operador, escrito| {
        if let Some(categoria) = categoria_de(operador) {
            let nombres = nombres_en(escrito);
            if operador == b"ID" {
                usos.en_fotos.extend(nombres.keys().cloned());
            }
            // De las propiedades solo cambian lo que se ve las capas.
            if categoria != PROPIEDADES || nombres.contains_key(b"OC".as_slice()) {
                usos.de[categoria].extend(nombres.into_keys());
            }
        }
        Some(())
    })?;
    Some(usos)
}

/// Junta de más a propósito (también lo que hay en textos): así nunca falta uno que sí se usa. Con cada
/// nombre, las categorías que lo pueden usar según la operación que le sigue.
fn nombres_en(contenido: &[u8]) -> BTreeMap<Vec<u8>, u8> {
    let mut nombres = BTreeMap::new();
    for resto in contenido.split(|&byte| byte == b'/').skip(1) {
        let fin = resto.iter().position(|&byte| !es_regular(byte));
        let (nombre, sigue) = resto.split_at(fin.unwrap_or(resto.len()));
        let mut palabras = sigue.split(|&byte| !es_regular(byte));
        let categorias = match palabras.find(|palabra| es_operador(palabra)) {
            Some(operador) => categoria_de(operador).map_or(0, |una| 1 << una),
            None => u8::MAX,
        };
        *nombres.entry(sin_escapes(nombre)).or_default() |= categorias;
    }
    nombres
}
