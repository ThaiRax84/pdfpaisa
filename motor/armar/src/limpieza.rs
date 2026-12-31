use crate::campos;
use crate::contenido::{Limpio, limpio, por_limpiar};
use crate::errores::{DEMASIADO_GRANDE, QUEDO_ALGO, Resultado};
use crate::hoja::Agregador;
use crate::jp2::jp2_sin_datos;
use crate::jpg::jpg_sin_datos;
use crate::lectura::{
    completo, decodificar, diccionario, filtros, heredado, hijo, lista, nombre, par, parametros,
    recorrer, resolver,
};
use crate::letras;
use crate::palabras::{Fin, Trozos, es_salto, sin_escapes};
use crate::sobras::sin_sobras;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Stream, dictionary};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

// Lista de lo que se queda: cualquier otra clave de una página puede traer datos de otra.
const DE_PAGINA: [&[u8]; 13] = [
    b"Type",
    b"Parent",
    b"Resources",
    b"MediaBox",
    b"CropBox",
    b"BleedBox",
    b"TrimBox",
    b"ArtBox",
    b"Rotate",
    b"Contents",
    b"Group",
    b"Annots",
    b"UserUnit",
];
const HEREDABLE_DE_PAGINA: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
const ANOTACIONES_CON_ANEXOS: [&[u8]; 6] = [
    b"3D",
    b"FileAttachment",
    b"Movie",
    b"RichMedia",
    b"Screen",
    b"Sound",
];
const ACCIONES_PERMITIDAS: [&[u8]; 4] = [b"GoTo", b"Named", b"SetOCGState", b"URI"];
const DE_ANOTACION: [&[u8]; 6] = [b"AA", b"AF", b"CreationDate", b"M", b"NM", b"StructParent"];
const DE_TODO_DICCIONARIO: [&[u8]; 3] = [b"LastModified", b"Metadata", b"PieceInfo"];
const DE_TODO_FLUJO: [&[u8]; 11] = [
    b"AF",
    b"Alternates",
    b"F",
    b"FDecodeParms",
    b"FFilter",
    b"Measure",
    b"OPI",
    b"PtData",
    b"Ref",
    b"StructParent",
    b"StructParents",
];
pub const CATEGORIAS: [&[u8]; 7] = [
    b"ColorSpace",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];
// Se usan sin que el contenido los nombre.
const ESPACIOS_IMPLICITOS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];
// Lo que abre un encabezado `JFIF`, que puede traer miniatura.
const FIRMA_DE_APP0: &[u8] = b"\xFF\xE0";
// Exif, XMP, Photoshop, miniatura JFXX y varias fotos en una; Exif y XMP dentro de JPEG 2000.
const FIRMAS_DE_DATOS: [&[u8]; 8] = [
    b"Exif\0\0",
    b"http://ns.adobe.com/x",
    b"Photoshop 3.0\0",
    b"JFXX\0",
    b"MPF\0",
    b"JpgTiffExif->JP2",
    b"\xbe\x7a\xcf\xcb\x97\xa9\x42\xe8\x9c\x71\x99\x94\x91\xe3\xaf\xac",
    b"<?xpacket",
];

/// Lo que hay que saber de un contenido.
#[derive(Default)]
struct Lectura {
    /// Los nombres que usa.
    nombres: BTreeSet<Vec<u8>>,
    /// Si puede haber algo que limpiarle dentro.
    por_limpiar: bool,
}

/// Lo que dice cada flujo de contenido; `None` si no se pudo leer.
type Lecturas = HashMap<ObjectId, Option<Lectura>>;

/// Las categorías y los nombres de unos recursos.
pub type Nombrados = BTreeSet<(&'static [u8], Vec<u8>)>;

/// Lo que se sabe de los archivos de donde salió un documento.
#[derive(Default)]
pub struct Antes {
    /// Las hojas de los que piden volver a dibujar sus campos.
    pub por_redibujar: HashSet<ObjectId>,
    /// Los recursos que tenía cada dueño: hojas, formas, tramas y letras. Los de una hoja llevan
    /// además los de cada uno de sus padres, que hay visores que los juntan.
    pub recursos: HashMap<ObjectId, Vec<Rc<Nombrados>>>,
}

/// Lo que hay que saber de un documento ya limpio.
#[derive(Debug, Default, PartialEq)]
pub struct Limpieza {
    /// Si quedó un contenido que no se pudo leer y que conserva todos sus recursos, porque no se
    /// sabe cuáles usa.
    pub conserva_de_mas: bool,
    /// Si quedó un contenido, una forma, una letra o una foto que no se pudo leer.
    pub dudas: bool,
    /// Campos que decían algo que su dibujo no muestra.
    pub campos_sin_dibujo: usize,
}

/// Deja en el documento solo lo que se ve en `paginas`. De las que estaban `por_redibujar` se avisa
/// si sus campos muestran algo distinto de lo que dicen.
pub fn limpiar(
    documento: &mut Document,
    paginas: &[ObjectId],
    antes: &Antes,
) -> Resultado<Limpieza> {
    let conservadas: HashSet<ObjectId> = paginas.iter().copied().collect();
    let sobrantes = sobrantes(documento, &conservadas);
    let capas = capas_de(documento);
    let mut agregador = Agregador::default();
    let mut recorte = Recorte::default();
    let mut campos_sin_dibujo = 0;
    for &pagina in paginas {
        limpiar_pagina(documento, pagina);
        campos_sin_dibujo += campos::pintar(
            documento,
            pagina,
            &mut agregador,
            &conservadas,
            antes.por_redibujar.contains(&pagina),
        )?;
        limpiar_anotaciones(documento, pagina, &conservadas);
    }
    // Antes que los recursos: los de un glifo que se va también sobran.
    let letras_completas = letras::recortar(documento, paginas);
    for &pagina in paginas {
        recorte.de_pagina(documento, pagina);
    }
    recorte.de_los_demas(documento);
    let catalogo = nuevo_arbol(documento, paginas).ok_or(DEMASIADO_GRANDE)?;
    documento.trailer = dictionary! { "Root" => catalogo };
    barrer(documento, catalogo, &sobrantes);
    if let Some(capas) = capas {
        poner_capas(documento, catalogo, capas);
    }
    let contenidos_sin_entender = limpiar_contenidos(documento, paginas, &recorte.lecturas);
    let flujos_sin_entender = limpiar_flujos(documento);
    let vive = |dueno| documento.objects.contains_key(dueno);
    let sin_leer = |(contenido, lectura): (_, &Option<_>)| lectura.is_none() && vive(contenido);
    let mut duenos = antes.recursos.iter();
    let sin_recurso = duenos.any(|(&dueno, habia)| recorte.le_falta(documento, dueno, habia));
    Ok(Limpieza {
        conserva_de_mas: recorte.ilegibles.iter().any(vive),
        dudas: letras_completas
            || contenidos_sin_entender
            || flujos_sin_entender
            || sin_recurso
            || recorte.lecturas.iter().any(sin_leer),
        campos_sin_dibujo,
    })
}

/// Si lo que se dibuja en una hoja lleva a un objeto que no existe, o si donde va un contenido o una
/// forma hay un diccionario: así deja lopdf un flujo mal escrito.
pub fn falta_algo(documento: &Document, paginas: &[ObjectId], fuera: ObjectId) -> bool {
    let sin_dibujo = |objeto: &Object| resolver(documento, objeto).as_dict().is_ok();
    let mut vistos: HashSet<ObjectId> = paginas.iter().copied().chain([fuera]).collect();
    let mut pendientes: Vec<&Object> = Vec::new();
    for hoja in paginas
        .iter()
        .filter_map(|&id| documento.get_dictionary(id).ok())
    {
        let contenido = hoja.get(b"Contents").ok();
        let partes = lista(documento, hoja, b"Contents").iter().chain(contenido);
        if partes.into_iter().any(sin_dibujo) {
            return true;
        }
        let apariencias = lista(documento, hoja, b"Annots")
            .iter()
            .filter_map(|nota| diccionario(resolver(documento, nota))?.get(b"AP").ok());
        pendientes.extend(contenido.into_iter().chain(hoja.get(b"Resources").ok()));
        pendientes.extend(apariencias);
    }
    while !pendientes.is_empty() {
        let mut citados = Vec::new();
        let mut falta = lleva_fuera(&pendientes, fuera);
        recorrer(pendientes, |objeto| {
            citados.extend(objeto.as_reference().ok().filter(|&id| vistos.insert(id)));
            let formas = diccionario(objeto).and_then(|de| hijo(documento, de, b"XObject"));
            falta |= formas.is_some_and(|formas| formas.iter().any(|(_, una)| sin_dibujo(una)));
        });
        falta |= citados
            .iter()
            .any(|citado| !documento.objects.contains_key(citado));
        if falta {
            return true;
        }
        pendientes = citados
            .iter()
            .filter_map(|citado| documento.objects.get(citado))
            .collect();
    }
    false
}

/// Si algo de `objetos` apunta a `fuera`, que es a donde lleva lo que no salió. Las propiedades de un
/// contenido no cuentan: no se dibujan.
fn lleva_fuera(objetos: &[&Object], fuera: ObjectId) -> bool {
    let es_fuera = |objeto: &Object| objeto.as_reference().is_ok_and(|id| id == fuera);
    let (mut todas, mut de_propiedades) = (0, 0);
    recorrer(objetos.iter().copied(), |objeto| {
        todas += usize::from(es_fuera(objeto));
        let propiedades = diccionario(objeto)
            .and_then(|de| de.get(b"Properties").ok())
            .and_then(diccionario);
        let suyas = propiedades.into_iter().flat_map(Dictionary::iter);
        de_propiedades += suyas.filter(|(_, una)| es_fuera(una)).count();
    });
    todas > de_propiedades
}

pub fn revisar(bytes: &[u8], esperadas: usize) -> Resultado<()> {
    let estricto = LoadOptions {
        strict: true,
        ..LoadOptions::default()
    };
    let documento = Document::load_mem_with_options(bytes, estricto).map_err(|_| QUEDO_ALGO)?;
    if documento.trailer.has(b"Info") {
        return Err(QUEDO_ALGO);
    }
    let mut paginas = 0;
    let mut pendientes: Vec<&Object> = documento.objects.values().collect();
    while let Some(objeto) = pendientes.pop() {
        let revisado = match objeto {
            Object::Array(lista) => {
                pendientes.extend(lista);
                continue;
            }
            Object::Dictionary(diccionario) => diccionario,
            Object::Stream(flujo) if imagen_con_datos(&documento, flujo) => return Err(QUEDO_ALGO),
            Object::Stream(flujo) => &flujo.dict,
            _ => continue,
        };
        if delata(&documento, revisado) {
            return Err(QUEDO_ALGO);
        }
        paginas += usize::from(nombre(&documento, revisado, b"Type") == Some(b"Page"));
        pendientes.extend(revisado.iter().map(|(_, valor)| valor));
    }
    if paginas == esperadas {
        Ok(())
    } else {
        Err(QUEDO_ALGO)
    }
}

fn diccionario_mut(objeto: &mut Object) -> Option<&mut Dictionary> {
    match objeto {
        Object::Dictionary(diccionario) => Some(diccionario),
        Object::Stream(flujo) => Some(&mut flujo.dict),
        _ => None,
    }
}

fn quitar(diccionario: &mut Dictionary, claves: &[&[u8]]) {
    for clave in claves {
        diccionario.remove(clave);
    }
}

/// Páginas que no salen y los nodos que llevan a ellas: ninguna referencia puede seguirlos.
fn sobrantes(documento: &Document, conservadas: &HashSet<ObjectId>) -> HashSet<ObjectId> {
    let por_tipo = documento.objects.iter().filter_map(|(&id, objeto)| {
        let tipo = nombre(documento, diccionario(objeto)?, b"Type")?;
        matches!(
            tipo,
            b"Page" | b"Pages" | b"Catalog" | b"StructTreeRoot" | b"StructElem"
        )
        .then_some(id)
    });
    documento
        .page_iter()
        .chain(por_tipo)
        .filter(|id| !conservadas.contains(id))
        .collect()
}

fn limpiar_pagina(documento: &mut Document, pagina: ObjectId) {
    let Ok(original) = documento.get_dictionary(pagina) else {
        return;
    };
    let mut limpia: Dictionary = DE_PAGINA
        .iter()
        .filter_map(|&clave| Some((clave, original.get(clave).ok()?.clone())))
        .collect();
    for clave in HEREDABLE_DE_PAGINA {
        if let Some(valor) = heredado(documento, original, clave) {
            limpia.set(clave, valor.clone());
        }
    }
    limpia.set("Type", "Page");
    documento.objects.insert(pagina, Object::Dictionary(limpia));
}

fn limpiar_anotaciones(
    documento: &mut Document,
    pagina: ObjectId,
    conservadas: &HashSet<ObjectId>,
) {
    let Ok(hoja) = documento.get_dictionary(pagina) else {
        return;
    };
    let quedan: Vec<(Object, Dictionary)> = lista(documento, hoja, b"Annots")
        .iter()
        .filter_map(|entrada| {
            let anotacion = resolver(documento, entrada).as_dict().ok()?;
            se_queda(documento, anotacion, conservadas)
                .then(|| (entrada.clone(), anotacion.clone()))
        })
        .collect();
    let vecinas: HashSet<ObjectId> = quedan
        .iter()
        .filter_map(|(entrada, _)| entrada.as_reference().ok())
        .collect();
    let mut anotaciones = Vec::with_capacity(quedan.len());
    for (entrada, mut anotacion) in quedan {
        limpiar_anotacion(documento, &mut anotacion, &vecinas);
        anotacion.set("P", pagina);
        if let Object::Reference(id) = entrada {
            documento.objects.insert(id, Object::Dictionary(anotacion));
            anotaciones.push(entrada);
        } else {
            anotaciones.push(Object::Dictionary(anotacion));
        }
    }
    if let Ok(hoja) = documento.get_dictionary_mut(pagina) {
        hoja.set("Annots", anotaciones);
    }
}

/// Si una anotación sale: a la vista, sin anexos y sin llevar a una hoja que no sale.
pub fn se_queda(
    documento: &Document,
    anotacion: &Dictionary,
    conservadas: &HashSet<ObjectId>,
) -> bool {
    // Sin `Subtype` no es una anotación: podría ser una página metida en la lista.
    let Some(clase) = nombre(documento, anotacion, b"Subtype") else {
        return false;
    };
    let oculta = anotacion
        .get(b"F")
        .and_then(|banderas| resolver(documento, banderas).as_i64())
        .is_ok_and(|banderas| banderas & 2 != 0);
    let ir_a = hijo(documento, anotacion, b"A")
        .filter(|accion| nombre(documento, accion, b"S") == Some(b"GoTo"))
        .and_then(|accion| accion.get(b"D").ok());
    !oculta
        && !ANOTACIONES_CON_ANEXOS.contains(&clase)
        && [anotacion.get(b"Dest").ok(), ir_a]
            .into_iter()
            .flatten()
            .filter(|destino| !resolver(documento, destino).is_null())
            .all(|destino| lleva_dentro(documento, destino, conservadas))
}

fn lleva_dentro(documento: &Document, destino: &Object, conservadas: &HashSet<ObjectId>) -> bool {
    let mut destino = resolver(documento, destino);
    if let Ok(envuelto) = destino.as_dict() {
        destino = resolver(documento, envuelto.get(b"D").unwrap_or(&Object::Null));
    }
    let hoja = destino.as_array().ok().and_then(|partes| partes.first());
    matches!(hoja, Some(Object::Reference(id)) if conservadas.contains(id))
}

fn limpiar_anotacion(
    documento: &Document,
    anotacion: &mut Dictionary,
    vecinas: &HashSet<ObjectId>,
) {
    quitar(anotacion, &DE_ANOTACION);
    for clave in [b"A".as_slice(), b"PA"] {
        let Ok(accion) = anotacion.get(clave) else {
            continue;
        };
        match accion_permitida(documento, accion) {
            Some(accion) => anotacion.set(clave, accion),
            None => quitar(anotacion, &[clave]),
        }
    }
    quitar(anotacion, &[b"T"]);
    for clave in [b"IRT".as_slice(), b"Parent", b"Popup"] {
        let fuera = anotacion
            .get(clave)
            .is_ok_and(|otra| !otra.as_reference().is_ok_and(|id| vecinas.contains(&id)));
        if fuera {
            quitar(anotacion, &[clave]);
        }
    }
}

/// Solo pasan las acciones conocidas, sin las que puedan venir encadenadas.
fn accion_permitida(documento: &Document, accion: &Object) -> Option<Dictionary> {
    let accion = resolver(documento, accion).as_dict().ok()?;
    if !ACCIONES_PERMITIDAS.contains(&nombre(documento, accion, b"S")?) {
        return None;
    }
    let mut accion = accion.clone();
    quitar(&mut accion, &[b"Next", b"SD"]);
    Some(accion)
}

/// Un diccionario de recursos compartido alcanza imágenes y letras de páginas que no salen:
/// cada dueño se queda con una copia de solo lo que su contenido nombra.
#[derive(Default)]
struct Recorte {
    lecturas: Lecturas,
    /// Los que se quedaron con todos sus recursos porque su contenido no se pudo leer.
    ilegibles: Vec<ObjectId>,
    /// Los nombres que usa cada dueño.
    pedidos: HashMap<ObjectId, BTreeSet<Vec<u8>>>,
}

impl Recorte {
    fn de_pagina(&mut self, documento: &mut Document, pagina: ObjectId) {
        let mut contenidos = documento.get_page_contents(pagina);
        let apariencias = apariencias(documento, pagina).into_iter();
        contenidos.extend(apariencias.filter(|&flujo| sin_recursos(documento, flujo)));
        self.recortar(documento, pagina, contenidos);
    }

    fn de_los_demas(&mut self, documento: &mut Document) {
        for dueno in con_recursos_propios(documento) {
            let contenidos = match documento.objects.get(&dueno) {
                Some(Object::Dictionary(fuente)) => glifos(documento, fuente),
                _ => vec![dueno],
            };
            self.recortar(documento, dueno, contenidos);
        }
    }

    fn recortar(&mut self, documento: &mut Document, dueno: ObjectId, contenidos: Vec<ObjectId>) {
        let recursos = documento
            .objects
            .get(&dueno)
            .and_then(diccionario)
            .and_then(|de| hijo(documento, de, b"Resources"));
        let ninguno = Dictionary::new();
        let usados = usados(
            documento,
            recursos.unwrap_or(&ninguno),
            contenidos,
            &mut self.lecturas,
        );
        if let Some(recursos) = recursos {
            let elegidos = elegir(documento, recursos, usados.as_ref());
            if usados.is_none() && !elegidos.is_empty() {
                self.ilegibles.push(dueno);
            }
            if let Some(de) = documento.objects.get_mut(&dueno).and_then(diccionario_mut) {
                de.set("Resources", elegidos);
            }
        }
        if let Some(usados) = usados {
            self.pedidos.insert(dueno, usados);
        }
    }

    /// Si `dueno` usa un recurso que `habia` en su archivo y ya no tiene. Se mira al final, sin
    /// confiar en lo que lo copió ni en lo que lo limpió.
    fn le_falta(&self, documento: &Document, dueno: ObjectId, habia: &[Rc<Nombrados>]) -> bool {
        let Some(de) = documento.objects.get(&dueno).and_then(diccionario) else {
            return false;
        };
        let Some(usados) = self.pedidos.get(&dueno) else {
            return false;
        };
        let quedan = nombrados(documento, de);
        let habia = habia.iter().flat_map(|unos| unos.iter());
        let mut pedidos = habia.filter(|(_, nombre)| usados.contains(nombre));
        pedidos.any(|pedido| !quedan.contains(pedido))
    }
}

/// Los recursos de `dueno` que llevan a algo. De las propiedades basta el nombre: lo que no salió de
/// ellas no se dibuja.
pub fn nombrados(documento: &Document, dueno: &Dictionary) -> Nombrados {
    let Some(recursos) = hijo(documento, dueno, b"Resources") else {
        return Nombrados::new();
    };
    CATEGORIAS
        .into_iter()
        .filter_map(|categoria| Some((categoria, hijo(documento, recursos, categoria)?)))
        .flat_map(|(categoria, suyos)| suyos.iter().map(move |uno| (categoria, uno)))
        .filter(|(categoria, (_, valor))| {
            *categoria == b"Properties" || !resolver(documento, valor).is_null()
        })
        .map(|(categoria, (nombre, _))| (categoria, nombre.clone()))
        .collect()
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

/// `None` si algún contenido no se pudo leer: entonces no se sabe qué sobra.
fn usados(
    documento: &Document,
    recursos: &Dictionary,
    mut contenidos: Vec<ObjectId>,
    lecturas: &mut Lecturas,
) -> Option<BTreeSet<Vec<u8>>> {
    let mut usados: BTreeSet<Vec<u8>> = ESPACIOS_IMPLICITOS.map(<[u8]>::to_vec).into();
    let mut leidos = HashSet::new();
    while let Some(contenido) = contenidos.pop() {
        if !leidos.insert(contenido) {
            continue;
        }
        let lectura = lecturas
            .entry(contenido)
            .or_insert_with(|| leer(documento, contenido));
        let mut nuevos: Vec<Vec<u8>> = lectura.as_ref()?.nombres.iter().cloned().collect();
        while let Some(nuevo) = nuevos.pop() {
            if !usados.insert(nuevo.clone()) {
                continue;
            }
            for categoria in CATEGORIAS {
                let entrada =
                    hijo(documento, recursos, categoria).and_then(|de| de.get(&nuevo).ok());
                if let Some(entrada) = entrada {
                    nuevos.extend(citados(documento, entrada));
                    contenidos.extend(pintados(documento, entrada));
                }
            }
        }
    }
    Some(usados)
}

fn elegir(
    documento: &Document,
    recursos: &Dictionary,
    usados: Option<&BTreeSet<Vec<u8>>>,
) -> Dictionary {
    let mut elegidos = Dictionary::new();
    if let Ok(conjuntos) = recursos.get(b"ProcSet") {
        elegidos.set("ProcSet", conjuntos.clone());
    }
    for categoria in CATEGORIAS {
        let Some(todos) = hijo(documento, recursos, categoria) else {
            // Si no lleva a ningún objeto se deja así, para que se note que falta.
            if let Ok(&Object::Reference(suelta)) = recursos.get(categoria)
                && !documento.objects.contains_key(&suelta)
            {
                elegidos.set(categoria, suelta);
            }
            continue;
        };
        let suyos: Dictionary = match usados {
            Some(usados) => usados
                .iter()
                .filter_map(|usado| Some((usado.clone(), todos.get(usado).ok()?.clone())))
                .collect(),
            None => todos.clone(),
        };
        if !suyos.is_empty() {
            elegidos.set(categoria, suyos);
        }
    }
    elegidos
}

/// Nombres de recursos que una entrada cita sin pasar por el contenido.
fn citados(documento: &Document, entrada: &Object) -> Vec<Vec<u8>> {
    let objeto = resolver(documento, entrada);
    let espacio = diccionario(objeto)
        .and_then(|de| de.get(b"ColorSpace").ok())
        .map_or(objeto, |espacio| resolver(documento, espacio));
    let partes = match espacio {
        Object::Array(partes) => partes.as_slice(),
        uno => std::slice::from_ref(uno),
    };
    partes
        .iter()
        .filter_map(|parte| parte.as_name().ok().map(<[u8]>::to_vec))
        .collect()
}

/// Flujos que una entrada pinta con los recursos de quien la usa, por no traer los suyos.
fn pintados(documento: &Document, entrada: &Object) -> Vec<ObjectId> {
    match documento.dereference(entrada) {
        Ok((Some(id), Object::Stream(flujo))) => (se_dibuja(documento, flujo)
            && sin_recursos(documento, id))
        .then_some(id)
        .into_iter()
        .collect(),
        // Una letra Type3, o un estado gráfico o trama que llega a una letra o a una máscara.
        Ok((_, Object::Dictionary(de))) => {
            let fuente = lista(documento, de, b"Font")
                .first()
                .and_then(|fuente| resolver(documento, fuente).as_dict().ok());
            let mascaras = [Some(de), hijo(documento, de, b"ExtGState")]
                .into_iter()
                .flatten()
                .filter_map(|estado| hijo(documento, estado, b"SMask"))
                .filter_map(|mascara| mascara.get(b"G").and_then(Object::as_reference).ok())
                .filter(|&grupo| sin_recursos(documento, grupo));
            [Some(de), fuente]
                .into_iter()
                .flatten()
                .flat_map(|fuente| glifos(documento, fuente))
                .chain(mascaras)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Si es una forma o una trama: su contenido se lee como el de una hoja.
pub fn se_dibuja(documento: &Document, flujo: &Stream) -> bool {
    flujo.dict.has(b"PatternType") || nombre(documento, &flujo.dict, b"Subtype") == Some(b"Form")
}

fn glifos(documento: &Document, fuente: &Dictionary) -> Vec<ObjectId> {
    hijo(documento, fuente, b"CharProcs")
        .into_iter()
        .flat_map(Dictionary::iter)
        .filter_map(|(_, glifo)| glifo.as_reference().ok())
        .filter(|&glifo| sin_recursos(documento, glifo))
        .collect()
}

fn sin_recursos(documento: &Document, id: ObjectId) -> bool {
    matches!(documento.objects.get(&id), Some(Object::Stream(flujo)) if !flujo.dict.has(b"Resources"))
}

/// Los dibujos de las anotaciones de una hoja, en todos sus estados.
pub fn apariencias(documento: &Document, pagina: ObjectId) -> Vec<ObjectId> {
    let Ok(hoja) = documento.get_dictionary(pagina) else {
        return Vec::new();
    };
    let mut flujos = Vec::new();
    let apariencias = lista(documento, hoja, b"Annots")
        .iter()
        .filter_map(|anotacion| resolver(documento, anotacion).as_dict().ok())
        .filter_map(|anotacion| hijo(documento, anotacion, b"AP"));
    for (_, apariencia) in apariencias.flat_map(Dictionary::iter) {
        match documento.dereference(apariencia) {
            Ok((Some(id), Object::Stream(_))) => flujos.push(id),
            Ok((_, Object::Dictionary(estados))) => flujos.extend(
                estados
                    .iter()
                    .filter_map(|(_, estado)| estado.as_reference().ok()),
            ),
            _ => {}
        }
    }
    flujos
}

fn leer(documento: &Document, id: ObjectId) -> Option<Lectura> {
    let Ok(Object::Stream(flujo)) = documento.get_object(id) else {
        return Some(Lectura::default());
    };
    let contenido = completo(documento, flujo)?;
    Some(Lectura {
        nombres: nombres_en(&contenido),
        por_limpiar: por_limpiar(&contenido),
    })
}

/// Junta de más a propósito (también lo que hay en textos): así nunca falta uno que sí se usa.
fn nombres_en(contenido: &[u8]) -> BTreeSet<Vec<u8>> {
    contenido
        .split(|&byte| byte == b'/')
        .skip(1)
        .map(|resto| {
            let fin = resto
                .iter()
                .position(|byte| b"\0\t\n\x0c\r ()<>[]{}%".contains(byte));
            sin_escapes(&resto[..fin.unwrap_or(resto.len())])
        })
        .collect()
}

fn es_dct(filtro: &[u8]) -> bool {
    matches!(filtro, b"DCTDecode" | b"DCT")
}

fn nuevo_arbol(documento: &mut Document, paginas: &[ObjectId]) -> Option<ObjectId> {
    let hojas: Vec<Object> = paginas.iter().map(|&id| id.into()).collect();
    let raiz = documento
        .try_add_object(dictionary! {
            "Type" => "Pages",
            "Count" => paginas.len() as i64,
            "Kids" => hojas,
        })
        .ok()?;
    for &pagina in paginas {
        documento
            .get_dictionary_mut(pagina)
            .ok()?
            .set("Parent", raiz);
    }
    documento
        .try_add_object(dictionary! { "Type" => "Catalog", "Pages" => raiz })
        .ok()
}

/// Deja en `documento` solo lo que se alcanza desde `raiz`, con pila y sin recursión.
fn barrer(documento: &mut Document, raiz: ObjectId, sobrantes: &HashSet<ObjectId>) {
    let mut vivos = BTreeMap::new();
    let mut pendientes = vec![raiz];
    while let Some(id) = pendientes.pop() {
        if let Some(mut objeto) = documento.objects.remove(&id) {
            sanear(&mut objeto, sobrantes, &mut pendientes);
            vivos.insert(id, objeto);
        }
    }
    documento.objects = vivos;
}

fn sanear(objeto: &mut Object, sobrantes: &HashSet<ObjectId>, pendientes: &mut Vec<ObjectId>) {
    let mut partes = vec![objeto];
    while let Some(parte) = partes.pop() {
        match parte {
            Object::Reference(id) if sobrantes.contains(id) => *parte = Object::Null,
            Object::Reference(id) => pendientes.push(*id),
            Object::Array(lista) => partes.extend(lista),
            // Un contenido puede nombrar uno entre sus propiedades: el nombre debe seguir ahí.
            Object::Dictionary(_) | Object::Stream(_)
                if matches!(parte.type_name(), Ok(b"Metadata")) =>
            {
                *parte = Dictionary::new().into();
            }
            Object::Dictionary(diccionario) => {
                quitar(diccionario, &DE_TODO_DICCIONARIO);
                partes.extend(diccionario.iter_mut().map(|(_, valor)| valor));
            }
            Object::Stream(flujo) => {
                quitar(&mut flujo.dict, &DE_TODO_DICCIONARIO);
                quitar(&mut flujo.dict, &DE_TODO_FLUJO);
                partes.extend(flujo.dict.iter_mut().map(|(_, valor)| valor));
            }
            _ => {}
        }
    }
}

/// Las capas y su estado, copiados del catálogo viejo antes de soltarlo.
fn capas_de(documento: &Document) -> Option<Dictionary> {
    let propiedades = hijo(documento, documento.catalog().ok()?, b"OCProperties")?;
    let mut estado = Dictionary::new();
    if let Some(original) = hijo(documento, propiedades, b"D") {
        for clave in [b"BaseState".as_slice(), b"OFF", b"ON"] {
            if let Ok(valor) = original.get(clave) {
                estado.set(clave, resolver(documento, valor).clone());
            }
        }
    }
    Some(dictionary! {
        "OCGs" => lista(documento, propiedades, b"OCGs").to_vec(),
        "D" => estado,
    })
}

/// Solo vuelven las capas que alguna página usa: el nombre de las demás también es un dato.
fn poner_capas(documento: &mut Document, catalogo: ObjectId, mut capas: Dictionary) {
    dejar_vivos(documento, &mut capas, b"OCGs");
    if lista(documento, &capas, b"OCGs").is_empty() {
        return;
    }
    if let Ok(Object::Dictionary(estado)) = capas.get_mut(b"D") {
        dejar_vivos(documento, estado, b"OFF");
        dejar_vivos(documento, estado, b"ON");
    }
    if let Ok(catalogo) = documento.get_dictionary_mut(catalogo) {
        catalogo.set("OCProperties", capas);
    }
}

fn dejar_vivos(documento: &Document, de: &mut Dictionary, clave: &[u8]) {
    if let Ok(Object::Array(lista)) = de.get_mut(clave) {
        lista.retain(
            |valor| matches!(valor, Object::Reference(id) if documento.objects.contains_key(id)),
        );
    }
}

/// Limpia lo que cada contenido trae dentro: sus comentarios y sus imágenes. Dice si hubo algo que no
/// se entendió.
fn limpiar_contenidos(documento: &mut Document, paginas: &[ObjectId], lecturas: &Lecturas) -> bool {
    let leidos = lecturas
        .iter()
        .filter(|(_, lectura)| lectura.as_ref().is_some_and(|una| una.por_limpiar))
        .map(|(&id, _)| id);
    // Una forma puede quedarse sin que ningún contenido la nombre.
    let sin_leer = documento.objects.iter().filter(|(id, objeto)| {
        let forma = objeto.as_stream().ok();
        !lecturas.contains_key(id)
            && forma.is_some_and(|forma| se_dibuja(documento, forma))
            && leer(documento, **id).is_none_or(|una| una.por_limpiar)
    });
    let ids: Vec<ObjectId> = leidos.chain(sin_leer.map(|(&id, _)| id)).collect();
    let mut sin_entender = false;
    let mut nuevos = HashMap::new();
    let mut finales = HashMap::new();
    for id in ids {
        let Some(Object::Stream(flujo)) = documento.objects.get(&id) else {
            continue;
        };
        let limpio = completo(documento, flujo).and_then(|contenido| {
            limpio(&contenido, |imagen| flujo_limpio(documento, imagen, false))
        });
        let Some(Limpio { nuevo, dudas, fin }) = limpio else {
            sin_entender = true;
            finales.insert(id, Fin::AMedias);
            continue;
        };
        sin_entender |= dudas;
        finales.insert(id, fin);
        if let Some(contenido) = nuevo {
            let mut nuevo = Stream::new(flujo.dict.clone(), Vec::new());
            nuevo.set_plain_content(contenido);
            // Si no se deja comprimir queda como está, que también se lee.
            let _ = nuevo.compress();
            nuevos.insert(id, nuevo);
        }
    }
    for contenidos in paginas
        .iter()
        .map(|&pagina| documento.get_page_contents(pagina))
    {
        let por_cambiar = contenidos.iter().any(|id| nuevos.contains_key(id));
        if por_cambiar && van_partidos(documento, &contenidos, &mut finales) {
            sin_entender = true;
            for contenido in contenidos {
                nuevos.remove(&contenido);
            }
        }
    }
    for (id, nuevo) in nuevos {
        documento.objects.insert(id, nuevo.into());
    }
    sin_entender
}

/// Si alguno de los contenidos de una hoja sigue en el que va después: solo, cada uno se leería mal.
fn van_partidos(
    documento: &Document,
    contenidos: &[ObjectId],
    finales: &mut HashMap<ObjectId, Fin>,
) -> bool {
    let leido = |id| completo(documento, documento.get_object(id).ok()?.as_stream().ok()?);
    contenidos.windows(2).any(|juntos| {
        let fin = *finales.entry(juntos[0]).or_insert_with(|| {
            leido(juntos[0]).map_or(Fin::AMedias, |contenido| {
                let mut trozos = Trozos::de(&contenido);
                trozos.by_ref().for_each(drop);
                trozos.fin()
            })
        });
        let en_otro_renglon = || {
            let sigue = leido(juntos[1]);
            sigue.is_some_and(|sigue| sigue.first().is_some_and(|&byte| es_salto(byte)))
        };
        match fin {
            Fin::Cerrado => false,
            Fin::EnComentario => !en_otro_renglon(),
            Fin::AMedias => true,
        }
    })
}

/// Quita los datos de las fotos y los bytes que siguen al final de cada flujo; dice si alguno no se
/// entendió y quedó como estaba.
fn limpiar_flujos(documento: &mut Document) -> bool {
    let ids: Vec<ObjectId> = documento.objects.keys().copied().collect();
    let de_jbig2 = compartidos_de_jbig2(documento);
    let mut sin_entender = false;
    for id in ids {
        let Some(Object::Stream(flujo)) = documento.objects.get(&id) else {
            continue;
        };
        let Some(limpio) = flujo_limpio(documento, flujo, de_jbig2.contains(&id)) else {
            sin_entender = true;
            continue;
        };
        if let Some(limpio) = limpio
            && let Some(Object::Stream(flujo)) = documento.objects.get_mut(&id)
        {
            limpio.poner_en(flujo);
        }
    }
    sin_entender
}

/// Lo que varias imágenes JBIG2 comparten va en un flujo aparte, que no dice qué es.
fn compartidos_de_jbig2(documento: &Document) -> HashSet<ObjectId> {
    let mut compartidos = HashSet::new();
    recorrer(documento.objects.values(), |objeto| {
        let suyo = diccionario(objeto).and_then(|de| de.get(b"JBIG2Globals").ok());
        compartidos.extend(suyo.and_then(|suyo| suyo.as_reference().ok()));
    });
    compartidos
}

pub struct FlujoLimpio {
    pub contenido: Vec<u8>,
    filtros: Vec<Vec<u8>>,
    parametros: Object,
}

impl FlujoLimpio {
    pub fn poner_en(self, flujo: &mut Stream) {
        let mut filtros: Vec<Object> = self.filtros.into_iter().map(Object::Name).collect();
        let (filtro, parametros) = match (filtros.len(), self.parametros) {
            (0, _) => (Object::Null, Object::Null),
            (1, Object::Array(mut partes)) => {
                let suyo = (!partes.is_empty()).then(|| partes.swap_remove(0));
                (filtros.swap_remove(0), suyo.unwrap_or(Object::Null))
            }
            (1, parametros) => (filtros.swap_remove(0), parametros),
            (_, parametros) => (filtros.into(), parametros),
        };
        flujo.dict.set("Filter", filtro);
        flujo.dict.set("DecodeParms", parametros);
        flujo.set_content(self.contenido);
    }
}

/// `Some(None)` si no hay nada que quitarle y `None` si no se entiende.
fn flujo_limpio(
    documento: &Document,
    flujo: &Stream,
    es_de_jbig2: bool,
) -> Option<Option<FlujoLimpio>> {
    let mut filtros = filtros(documento, flujo)?;
    let (contenido, desde) = if let Some(encima) = encima_de_la_foto(&filtros) {
        let foto = foto_limpia(documento, flujo, &filtros, encima)?;
        if es_dct(&filtros[encima]) {
            filtros[encima] = b"DCTDecode".to_vec();
        }
        (foto, encima)
    } else {
        let Some(limpio) = sin_sobras(documento, flujo, es_de_jbig2)? else {
            return Some(None);
        };
        (limpio.contenido, limpio.desde)
    };
    let parametros = match parametros(documento, flujo) {
        Object::Array(mut partes) => partes.split_off(desde.min(partes.len())).into(),
        uno => uno,
    };
    Some(Some(FlujoLimpio {
        contenido,
        filtros: filtros.split_off(desde.min(filtros.len())),
        parametros,
    }))
}

/// Cuántos filtros hay que quitar para llegar a la foto; `None` si no es una.
fn encima_de_la_foto(filtros: &[Vec<u8>]) -> Option<usize> {
    let es_foto = |filtro: &Vec<u8>| es_dct(filtro) || filtro == b"JPXDecode";
    filtros.iter().position(es_foto)
}

/// La foto sin datos y sin los filtros que trae encima; `None` si no se entiende.
fn foto_limpia(
    documento: &Document,
    flujo: &Stream,
    filtros: &[Vec<u8>],
    encima: usize,
) -> Option<Vec<u8>> {
    let [filtro] = &filtros[encima..] else {
        return None;
    };
    let foto = decodificar(documento, flujo, encima)?;
    if es_dct(filtro) {
        jpg_sin_datos(&foto).ok()
    } else {
        jp2_sin_datos(&foto)
    }
}

/// Busca las firmas en toda la imagen, sin leer segmentos ni cajas: un error de los que la limpian
/// no la engaña.
fn imagen_con_datos(documento: &Document, flujo: &Stream) -> bool {
    let Some(filtros) = filtros(documento, flujo) else {
        return true;
    };
    let Some(encima) = encima_de_la_foto(&filtros) else {
        return false;
    };
    decodificar(documento, flujo, encima).is_none_or(|imagen| trae_datos(&imagen))
}

/// Un solo recorrido para todas las firmas: las imágenes son casi todo el peso de un escaneo.
fn trae_datos(imagen: &[u8]) -> bool {
    let empieza_una = |a, b| {
        let app0 = (a == FIRMA_DE_APP0[0]) & (b == FIRMA_DE_APP0[1]);
        FIRMAS_DE_DATOS
            .iter()
            .fold(app0, |hay, firma| hay | ((firma[0] == a) & (firma[1] == b)))
    };
    let mut desde = 0;
    while let Some(inicio) = par(imagen, desde, empieza_una) {
        let cola = &imagen[inicio..];
        if con_miniatura(cola) || FIRMAS_DE_DATOS.iter().any(|firma| cola.starts_with(firma)) {
            return true;
        }
        desde = inicio + 1;
    }
    false
}

/// `FF E0`, el largo, `JFIF`, siete bytes y las medidas de la miniatura.
fn con_miniatura(segmento: &[u8]) -> bool {
    segmento.starts_with(FIRMA_DE_APP0)
        && segmento.get(4..9) == Some(b"JFIF\0")
        && segmento.get(2..4) >= Some(&[0, 16])
        && segmento.get(16..18) != Some(&[0, 0])
}

/// Lo que nunca debe quedar en un diccionario del archivo que sale.
fn delata(documento: &Document, de: &Dictionary) -> bool {
    // `JS` o `JavaScript` sueltos pueden ser el nombre de un estado o de un recurso.
    let codigo = de
        .get(b"JS")
        .is_ok_and(|js| de.has(b"S") || resolver(documento, js).as_str().is_ok());
    let arbol_de_codigos = de
        .get(b"JavaScript")
        .is_ok_and(|arbol| resolver(documento, arbol).as_dict().is_ok());
    codigo
        || arbol_de_codigos
        || de.has(b"Metadata")
        || de.has(b"PieceInfo")
        || nombre(documento, de, b"Type") == Some(b"Metadata")
        || nombre(documento, de, b"Subtype") == Some(b"Widget")
        || nombre(documento, de, b"S") == Some(b"JavaScript")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::errores::NO_ES_IMAGEN;
    use crate::jp2::pruebas as jp2;
    use crate::lectura::contiene;

    const EXIF: &[u8] = b"Exif\0\0GPS-SECRETO";

    fn flujo(documento: &mut Document, de: Dictionary, contenido: &[u8]) -> ObjectId {
        documento.add_object(Stream::new(de, contenido.to_vec()))
    }

    fn forma(documento: &mut Document, recursos: Option<ObjectId>, contenido: &[u8]) -> ObjectId {
        let mut de = dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()],
        };
        if let Some(recursos) = recursos {
            de.set("Resources", recursos);
        }
        flujo(documento, de, contenido)
    }

    fn pagina(documento: &mut Document, contenido: &[u8], mut extra: Dictionary) -> ObjectId {
        let contenido = flujo(documento, Dictionary::new(), contenido);
        extra.set("Type", "Page");
        extra.set("Contents", contenido);
        documento.add_object(extra)
    }

    /// Arma el árbol y el catálogo; `catalogo` son las claves que se le agregan.
    fn cerrar(documento: &mut Document, paginas: &[ObjectId], mut catalogo: Dictionary) {
        let hojas: Vec<Object> = paginas.iter().map(|&id| id.into()).collect();
        let raiz = documento.add_object(dictionary! {
            "Type" => "Pages",
            "Count" => paginas.len() as i64,
            "Kids" => hojas,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        for &id in paginas {
            documento
                .get_dictionary_mut(id)
                .unwrap()
                .set("Parent", raiz);
        }
        catalogo.set("Type", "Catalog");
        catalogo.set("Pages", raiz);
        let catalogo = documento.add_object(catalogo);
        documento.trailer.set("Root", catalogo);
    }

    fn texto(valor: &str) -> Object {
        Object::string_literal(valor)
    }

    /// Guarda sin comprimir, para buscar en los bytes, y comprimido, para `revisar`.
    fn guardado(documento: &mut Document, paginas: &[ObjectId]) -> Vec<u8> {
        let mut moderno = Vec::new();
        documento.save_modern(&mut moderno).unwrap();
        assert_eq!(revisar(&moderno, paginas.len()), Ok(()));
        let mut plano = Vec::new();
        documento.save_to(&mut plano).unwrap();
        plano
    }

    fn limpio(documento: &mut Document, paginas: &[ObjectId]) -> Vec<u8> {
        limpiar(documento, paginas, &Antes::default()).unwrap();
        guardado(documento, paginas)
    }

    fn tiene(bytes: &[u8], buscado: &str) -> bool {
        contiene(bytes, buscado.as_bytes())
    }

    fn anotaciones(documento: &Document, pagina: ObjectId) -> Vec<Dictionary> {
        let hoja = documento.get_dictionary(pagina).unwrap();
        lista(documento, hoja, b"Annots")
            .iter()
            .map(|a| resolver(documento, a).as_dict().unwrap().clone())
            .collect()
    }

    fn una_revision(documento: &mut Document, paginas: usize) -> Resultado<()> {
        let mut bytes = Vec::new();
        documento.save_modern(&mut bytes).unwrap();
        revisar(&bytes, paginas)
    }

    #[test]
    fn la_pagina_quitada_no_queda_por_ningun_camino() {
        let mut d = Document::with_version("1.7");
        let quitada = pagina(&mut d, b"BT (SECRETO-PAGINA) Tj ET", Dictionary::new());
        let cuenta_hilo = d.new_object_id();
        let hilo = d.add_object(dictionary! {
            "F" => cuenta_hilo,
            "I" => dictionary! { "Title" => texto("SECRETO-HILO") },
        });
        d.objects.insert(
            cuenta_hilo,
            dictionary! { "T" => hilo, "P" => quitada, "N" => cuenta_hilo }.into(),
        );
        let campo = d.new_object_id();
        let apariencia_ajena = forma(&mut d, None, b"BT (SECRETO-CAMPO) Tj ET");
        let ajeno = d.add_object(dictionary! {
            "Subtype" => "Widget",
            "Parent" => campo,
            "AP" => dictionary! { "N" => apariencia_ajena },
        });
        let apariencia = forma(&mut d, None, b"BT (VISIBLE) Tj ET");
        let propio = d.add_object(dictionary! {
            "Subtype" => "Widget",
            "Parent" => campo,
            "Rect" => vec![0.into(), 0.into(), 10.into(), 10.into()],
            "AP" => dictionary! { "N" => apariencia },
        });
        d.objects.insert(
            campo,
            dictionary! {
                "FT" => "Tx",
                "T" => texto("nombre-del-campo"),
                "V" => texto("VISIBLE"),
                "DA" => texto("/Helv 0 Tf"),
                "Kids" => vec![propio.into(), ajeno.into()],
            }
            .into(),
        );
        let liga = d.add_object(dictionary! {
            "Subtype" => "Link",
            "Dest" => vec![quitada.into(), "Fit".into()],
        });
        let por_accion = d.add_object(dictionary! {
            "Subtype" => "Link",
            "A" => dictionary! { "S" => "GoTo", "D" => vec![quitada.into(), "Fit".into()] },
        });
        let por_nombre = d.add_object(dictionary! {
            "Subtype" => "Link",
            "Dest" => texto("SECRETO-NOMBRE"),
        });
        let respuesta = d.add_object(
            dictionary! { "Subtype" => "Text", "Contents" => texto("SECRETO-RESPUESTA") },
        );
        let nota = d.add_object(dictionary! { "Subtype" => "Text", "IRT" => respuesta });
        let quedada = pagina(
            &mut d,
            b"BT (se queda) Tj ET",
            dictionary! {
                "Annots" => vec![liga.into(), por_accion.into(), por_nombre.into(), propio.into(), nota.into()],
                "B" => vec![cuenta_hilo.into()],
            },
        );
        let marcador = d.add_object(dictionary! {
            "Title" => texto("SECRETO-MARCADOR"),
            "Dest" => vec![quitada.into(), "Fit".into()],
        });
        let marcadores = d.add_object(dictionary! { "First" => marcador, "Last" => marcador });
        let catalogo = dictionary! {
            "Outlines" => marcadores,
            "Threads" => vec![hilo.into()],
            "Names" => dictionary! { "Dests" => dictionary! {
                "Names" => vec![texto("SECRETO-NOMBRE"), vec![quitada.into(), "Fit".into()].into()],
            } },
            "AcroForm" => dictionary! { "Fields" => vec![campo.into()], "XFA" => texto("SECRETO-XFA") },
        };
        cerrar(&mut d, &[quedada, quitada], catalogo);

        let bytes = limpio(&mut d, &[quedada]);

        assert!(!tiene(&bytes, "SECRETO"));
        assert!(tiene(&bytes, "se queda") && tiene(&bytes, "VISIBLE"));
        assert!(!tiene(&bytes, "nombre-del-campo") && !tiene(&bytes, "Widget"));
        let quedan = anotaciones(&d, quedada);
        assert_eq!(quedan.len(), 1);
        assert!(!quedan[0].has(b"IRT"));
    }

    #[test]
    fn un_recurso_compartido_no_arrastra_lo_de_otra_pagina() {
        let mut d = Document::with_version("1.7");
        let compartidos = d.new_object_id();
        let imagen = |d: &mut Document, contenido: &str| {
            flujo(
                d,
                dictionary! { "Type" => "XObject", "Subtype" => "Image" },
                contenido.as_bytes(),
            )
        };
        let de_la_quedada = imagen(&mut d, "PIXELES-DIRECTOS");
        let de_la_forma = imagen(&mut d, "PIXELES-DE-FORMA");
        let de_la_otra = imagen(&mut d, "SECRETO-IMAGEN");
        let sin_recursos = forma(&mut d, None, b"/Fo#32 Do");
        let con_recursos = forma(&mut d, Some(compartidos), b"BT /F1 9 Tf (hola) Tj ET");
        let glifo = flujo(&mut d, Dictionary::new(), b"/Glifo Do");
        let de_glifo = imagen(&mut d, "PIXELES-DE-GLIFO");
        let type3 = d.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type3",
            "CharProcs" => dictionary! { "a" => glifo },
        });
        let mascara = forma(&mut d, None, b"/Sombra Do");
        let de_mascara = imagen(&mut d, "PIXELES-DE-MASCARA");
        let estado = d.add_object(
            dictionary! { "SMask" => dictionary! { "S" => "Luminosity", "G" => mascara } },
        );
        let fuente = d.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        d.objects.insert(
            compartidos,
            dictionary! {
                "XObject" => dictionary! {
                    "Im1" => de_la_quedada, "Fo2" => de_la_forma, "Im3" => de_la_otra,
                    "Fx" => sin_recursos, "Fy" => con_recursos, "Glifo" => de_glifo, "Sombra" => de_mascara,
                },
                "Font" => dictionary! { "F1" => fuente, "T3" => type3 },
                "ExtGState" => dictionary! { "G1" => estado },
                "Pegado" => texto("SECRETO-CLAVE"),
            }
            .into(),
        );
        let con = || dictionary! { "Resources" => compartidos };
        let quedada = pagina(
            &mut d,
            b"q /G1 gs /Im1 Do /Fx Do /Fy Do BT /T3 9 Tf (a) Tj ET Q",
            con(),
        );
        let quitada = pagina(&mut d, b"/Im3 Do", con());
        cerrar(&mut d, &[quedada, quitada], Dictionary::new());

        let bytes = limpio(&mut d, &[quedada]);

        assert!(!tiene(&bytes, "SECRETO"));
        for pixeles in [
            "DIRECTOS",
            "DE-FORMA",
            "DE-GLIFO",
            "DE-MASCARA",
            "Helvetica",
        ] {
            assert!(tiene(&bytes, pixeles), "falta {pixeles}");
        }
        let de_la_forma = d.get_object(con_recursos).unwrap().as_stream().unwrap();
        let recursos = de_la_forma
            .dict
            .get(b"Resources")
            .unwrap()
            .as_dict()
            .unwrap();
        assert!(recursos.has(b"Font") && !recursos.has(b"XObject"));
    }

    #[test]
    fn los_recursos_heredados_bajan_recortados_a_la_pagina() {
        let mut d = Document::with_version("1.7");
        let ajena = forma(&mut d, None, b"(SECRETO-HEREDADO)");
        let suya = forma(&mut d, None, b"(HEREDADO-VISIBLE)");
        let quedada = pagina(&mut d, b"/A Do", Dictionary::new());
        cerrar(&mut d, &[quedada], Dictionary::new());
        let raiz = d
            .get_dictionary(quedada)
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        d.get_dictionary_mut(raiz).unwrap().set(
            "Resources",
            dictionary! { "XObject" => dictionary! { "A" => suya, "B" => ajena } },
        );

        let bytes = limpio(&mut d, &[quedada]);

        assert!(tiene(&bytes, "HEREDADO-VISIBLE") && !tiene(&bytes, "SECRETO"));
        let hoja = d.get_dictionary(quedada).unwrap();
        assert!(hoja.has(b"Resources") && hoja.has(b"MediaBox"));
    }

    #[test]
    fn un_contenido_que_no_se_puede_leer_conserva_sus_recursos() {
        let mut d = Document::with_version("1.7");
        let suya = forma(&mut d, None, b"(SIGUE-AQUI)");
        let raro = flujo(&mut d, dictionary! { "Filter" => "Desconocido" }, b"????");
        let quedada = d.add_object(dictionary! {
            "Type" => "Page",
            "Contents" => raro,
            "Resources" => dictionary! { "XObject" => dictionary! { "A" => suya } },
        });
        cerrar(&mut d, &[quedada], Dictionary::new());

        let bytes = limpio(&mut d, &[quedada]);

        assert!(tiene(&bytes, "SIGUE-AQUI"));
    }

    #[test]
    fn quita_los_datos_ocultos() {
        let mut d = Document::with_version("1.7");
        let xmp = flujo(&mut d, dictionary! { "Type" => "Metadata" }, b"SECRETO-XMP");
        let miniatura = flujo(&mut d, Dictionary::new(), b"SECRETO-MINIATURA");
        let privado = d.add_object(dictionary! { "Dato" => texto("SECRETO-PIEZA") });
        let guion =
            d.add_object(dictionary! { "S" => "JavaScript", "JS" => texto("SECRETO-GUION") });
        let externo = forma(&mut d, None, b"(forma)");
        {
            let de = &mut d
                .get_object_mut(externo)
                .unwrap()
                .as_stream_mut()
                .unwrap()
                .dict;
            de.set("Metadata", xmp);
            de.set("OPI", dictionary! { "F" => texto("SECRETO-RUTA") });
        }
        let anexo = flujo(&mut d, Dictionary::new(), b"SECRETO-ANEXO");
        let con = |clave: &str, valor: Object| {
            let mut anotacion = dictionary! {
                "Subtype" => "Link",
                "T" => texto("SECRETO-AUTOR"),
                "M" => texto("SECRETO-FECHA"),
                "CreationDate" => texto("SECRETO-CREADA"),
                "NM" => texto("SECRETO-CLAVE"),
                "AA" => dictionary! { "E" => guion },
            };
            anotacion.set(clave, valor);
            anotacion
        };
        let acciones: Vec<Object> = ["JavaScript", "Launch", "SubmitForm", "ImportData", "GoToR", "GoToE", "Rendition"]
            .into_iter()
            .map(|tipo| {
                let accion = dictionary! { "S" => tipo, "F" => texto("SECRETO-ACCION"), "JS" => texto("SECRETO-JS") };
                d.add_object(con("A", accion.into())).into()
            })
            .collect();
        let liga = d.add_object(con(
            "A",
            dictionary! { "S" => "URI", "URI" => texto("https://ejemplo.mx"), "Next" => guion }
                .into(),
        ));
        let adjunto = d.add_object(dictionary! { "Subtype" => "FileAttachment", "FS" => dictionary! { "EF" => dictionary! { "F" => anexo } } });
        let oculta = d.add_object(
            dictionary! { "Subtype" => "Text", "F" => 2, "Contents" => texto("SECRETO-OCULTA") },
        );
        let firma = d.add_object(dictionary! { "Name" => texto("SECRETO-FIRMANTE") });
        let widget = d.add_object(dictionary! { "Subtype" => "Widget", "T" => texto("campo"), "FT" => "Sig", "V" => firma });
        let grupo = d.add_object(dictionary! { "FT" => "Btn", "V" => "SECRETO-ELEGIDO" });
        let boton =
            d.add_object(dictionary! { "Subtype" => "Widget", "Parent" => grupo, "AS" => "Off" });
        let mut annots = acciones;
        annots.extend([liga, adjunto, oculta, widget, boton].map(Object::from));
        let quedada = pagina(
            &mut d,
            b"/Fm Do",
            dictionary! {
                "Annots" => annots,
                "Resources" => dictionary! { "XObject" => dictionary! { "Fm" => externo } },
                "Metadata" => xmp,
                "PieceInfo" => dictionary! { "App" => privado },
                "LastModified" => texto("SECRETO-MODIFICADA"),
                "Thumb" => miniatura,
                "AA" => dictionary! { "O" => guion },
                "StructParents" => 0,
                "Tabs" => "S",
                "Apodo" => texto("SECRETO-PROPIO"),
            },
        );
        let catalogo = dictionary! {
            "Metadata" => xmp,
            "OpenAction" => guion,
            "Names" => dictionary! { "JavaScript" => dictionary! { "Names" => vec![texto("a"), guion.into()] } },
        };
        cerrar(&mut d, &[quedada], catalogo);
        let info = d.add_object(dictionary! { "Author" => texto("SECRETO-INFO") });
        d.trailer.set("Info", info);
        d.trailer
            .set("ID", vec![texto("SECRETO-ID"), texto("SECRETO-ID")]);

        let bytes = limpio(&mut d, &[quedada]);

        assert!(
            !tiene(&bytes, "SECRETO"),
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        assert!(tiene(&bytes, "https://ejemplo.mx"));
        assert!(
            !tiene(&bytes, "/Thumb") && !tiene(&bytes, "/StructParents") && !tiene(&bytes, "/Tabs")
        );
        let quedan = anotaciones(&d, quedada);
        assert_eq!(quedan.len(), 8);
        assert!(quedan[..7].iter().all(|a| !a.has(b"A") && !a.has(b"T")));
        assert!(!tiene(&bytes, "campo") && !tiene(&bytes, "Widget"));
    }

    #[test]
    fn los_circulos_terminan() {
        let mut d = Document::with_version("1.7");
        let (ida, vuelta) = (d.new_object_id(), d.new_object_id());
        d.objects.insert(ida, Object::Reference(vuelta));
        d.objects.insert(vuelta, Object::Reference(ida));
        let campo = d.new_object_id();
        let widget = d.add_object(dictionary! { "Subtype" => "Widget", "Parent" => campo });
        d.objects.insert(
            campo,
            dictionary! { "Parent" => campo, "Kids" => vec![widget.into()] }.into(),
        );
        let nota = d.new_object_id();
        d.objects.insert(
            nota,
            dictionary! { "Subtype" => "Text", "IRT" => nota, "Popup" => nota, "Dest" => ida }
                .into(),
        );
        let formas = d.new_object_id();
        let gira = forma(&mut d, None, b"/Gira Do /G gs");
        let estado = d.new_object_id();
        d.objects.insert(
            estado,
            dictionary! { "SMask" => dictionary! { "G" => gira }, "ExtGState" => estado, "Font" => vec![estado.into()], "CharProcs" => estado }.into(),
        );
        d.objects.insert(
            formas,
            dictionary! { "XObject" => dictionary! { "Gira" => gira, "Ida" => ida }, "ExtGState" => dictionary! { "G" => estado }, "Font" => ida }.into(),
        );
        let quedada = pagina(
            &mut d,
            b"/Gira Do /Ida Do",
            dictionary! { "Annots" => vec![widget.into(), nota.into(), ida.into()], "Resources" => formas },
        );
        cerrar(&mut d, &[quedada], dictionary! { "OCProperties" => ida });
        let raiz = d
            .get_dictionary(quedada)
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        let nodo = d.get_dictionary_mut(raiz).unwrap();
        nodo.set("Parent", raiz);
        nodo.set("Kids", vec![raiz.into(), quedada.into()]);
        d.get_dictionary_mut(quedada)
            .unwrap()
            .set("Parent", quedada);

        limpiar(&mut d, &[quedada], &Antes::default()).unwrap();

        assert_eq!(una_revision(&mut d, 1), Ok(()));
    }

    #[test]
    fn las_capas_sin_uso_no_dejan_su_nombre() {
        let mut d = Document::with_version("1.7");
        let capa = |d: &mut Document, nombre: &str| {
            d.add_object(dictionary! { "Type" => "OCG", "Name" => texto(nombre) })
        };
        let visible = capa(&mut d, "planos");
        let apagada = capa(&mut d, "borrador");
        let ajena = capa(&mut d, "SECRETO-CAPA");
        let recursos = |a, b| {
            dictionary! { "Resources" => dictionary! { "Properties" => dictionary! { "P1" => a, "P2" => b } } }
        };
        let quedada = pagina(
            &mut d,
            b"/OC /P1 BDC EMC /OC /P2 BDC EMC",
            recursos(visible, apagada),
        );
        let quitada = pagina(&mut d, b"/OC /P1 BDC EMC", recursos(ajena, ajena));
        let todas: Vec<Object> = [visible, apagada, ajena].map(Object::from).into();
        let estado = d.add_object(dictionary! {
            "BaseState" => "ON",
            "OFF" => vec![apagada.into(), ajena.into()],
            "Order" => vec![texto("SECRETO-ORDEN"), ajena.into()],
        });
        let catalogo =
            dictionary! { "OCProperties" => dictionary! { "OCGs" => todas, "D" => estado } };
        cerrar(&mut d, &[quedada, quitada], catalogo);

        let bytes = limpio(&mut d, &[quedada]);

        assert!(!tiene(&bytes, "SECRETO"));
        let propiedades = d
            .catalog()
            .unwrap()
            .get(b"OCProperties")
            .unwrap()
            .as_dict()
            .unwrap();
        let grupos = propiedades.get(b"OCGs").unwrap().as_array().unwrap();
        assert_eq!(grupos, &[visible.into(), apagada.into()]);
        let estado = propiedades.get(b"D").unwrap().as_dict().unwrap();
        assert_eq!(
            estado.get(b"OFF").unwrap().as_array().unwrap(),
            &[apagada.into()]
        );
    }

    fn segmento_de(codigo: u8, carga: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0xFF, codigo];
        bytes.extend((carga.len() as u16 + 2).to_be_bytes());
        bytes.extend(carga);
        bytes
    }

    fn jpg_de(partes: &[&[u8]]) -> Vec<u8> {
        let mut jpg = vec![0xFF, 0xD8];
        partes.iter().for_each(|parte| jpg.extend(*parte));
        jpg
    }

    // Miniatura de un pixel.
    const CON_MINIATURA: &[u8] = b"JFIF\0\x01\x02\0\0\x01\0\x01\x01\x01rgb";
    const XMP_DE_JP2: &[u8] =
        b"\0\0\0\x1buuid\xbe\x7a\xcf\xcb\x97\xa9\x42\xe8\x9c\x71\x99\x94\x91\xe3\xaf\xacxmp";
    const COMPRIMIDO: &[u8] = &[1, 2, 0xFF, 0x00, 0xFF, 0xD0, 3, 0xFF, 0xD7, 4];

    fn marco() -> Vec<u8> {
        segmento_de(0xC0, &[8, 0, 1, 0, 1, 1, 1, 0x11, 0])
    }

    fn barrido() -> Vec<u8> {
        segmento_de(0xDA, &[1, 1, 0, 0, 63, 0])
    }

    #[test]
    fn el_jpg_pierde_sus_datos_y_nada_mas() {
        let jfif = segmento_de(0xE0, b"JFIF\0..");
        let icc = segmento_de(0xE2, b"ICC_PROFILE\0\x01\x01perfil");
        let adobe = segmento_de(0xEE, b"Adobe\0\x64\0\0\0\0\x01");
        let tabla = segmento_de(0xDB, &[&[0], [7; 64].as_slice()].concat());
        let (marco, barrido) = (marco(), barrido());
        let exif = segmento_de(0xE1, EXIF);
        let fuera: Vec<u8> = [
            exif.clone(),
            segmento_de(0xE2, b"MPF\0"),
            segmento_de(0xED, b"Photoshop"),
            segmento_de(0xEF, b"x"),
            segmento_de(0xFE, b"comentario"),
        ]
        .concat();
        let fin: &[u8] = &[0xFF, 0xD9];
        let con_datos = jpg_de(&[
            &jfif,
            &fuera,
            &icc,
            &adobe,
            &tabla,
            &marco,
            &barrido,
            COMPRIMIDO,
            &exif,
            &[0xFF, 0xFF],
            &barrido,
            COMPRIMIDO,
            fin,
            b"video pegado al final",
            &exif,
        ]);
        let sin_datos = jpg_de(&[
            &adobe, &tabla, &marco, &barrido, COMPRIMIDO, &barrido, COMPRIMIDO, fin,
        ]);
        assert_eq!(jpg_sin_datos(&con_datos), Ok(sin_datos));
    }

    #[test]
    fn el_jpg_pierde_sus_miniaturas_y_lo_que_no_se_usa_para_verlo() {
        let imagen = [&marco(), &barrido(), COMPRIMIDO, &[0xFF, 0xD9]].concat();
        let con_todo = jpg_de(&[
            &segmento_de(0xE0, CON_MINIATURA),
            &segmento_de(0xE0, b"JFXX\0\x10mini"),
            &segmento_de(0xEE, b"Adobe\0\x64\0\0\0\0\x01SECRETO"),
            &segmento_de(0xEE, b"otro"),
            &segmento_de(0xF0, b"SECRETO"),
            &imagen,
        ]);
        let limpio = jpg_de(&[&segmento_de(0xEE, b"Adobe\0\x64\0\0\0\0\x01"), &imagen]);
        assert_eq!(jpg_sin_datos(&con_todo), Ok(limpio.clone()));
        assert!(trae_datos(&con_todo) && !trae_datos(&limpio));
    }

    #[test]
    fn el_jpg_sin_final_se_limpia_y_el_que_no_se_entiende_se_rechaza() {
        let exif = segmento_de(0xE1, EXIF);
        let imagen = [&marco(), &barrido(), COMPRIMIDO].concat();
        let cortado = jpg_de(&[&exif, &imagen]);
        assert_eq!(jpg_sin_datos(&cortado), Ok(jpg_de(&[&imagen])));
        let malos: [&[u8]; 7] = [
            b"PNG",
            &[0xFF, 0xD8],
            &[0xFF, 0xD8, 0xFF, 0xD9],
            &[0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x01],
            &[0xFF, 0xD8, 0xFF, 0xE1, 0xFF, 0xFF, 1],
            &[0xFF, 0xD8, 0x00, 0xE1],
            &[0xFF, 0xD8, 0xFF, 0xD8],
        ];
        for malo in malos {
            assert_eq!(jpg_sin_datos(malo), Err(NO_ES_IMAGEN), "{malo:02X?}");
        }
        for corte in 0..cortado.len() {
            let _ = jpg_sin_datos(&cortado[..corte]);
        }
    }

    fn con_imagen(filtros: Object, contenido: Vec<u8>) -> (Document, ObjectId, ObjectId) {
        let mut d = Document::with_version("1.7");
        let de = dictionary! { "Type" => "XObject", "Subtype" => "Image", "Filter" => filtros };
        let imagen = flujo(&mut d, de, &contenido);
        let hoja = pagina(
            &mut d,
            b"/I Do",
            dictionary! { "Resources" => dictionary! { "XObject" => dictionary! { "I" => imagen } } },
        );
        cerrar(&mut d, &[hoja], Dictionary::new());
        (d, hoja, imagen)
    }

    fn jpg_con_exif() -> Vec<u8> {
        jpg_de(&[
            &segmento_de(0xE1, EXIF),
            &marco(),
            &barrido(),
            COMPRIMIDO,
            &[0xFF, 0xD9],
        ])
    }

    #[test]
    fn el_jpg_de_un_pdf_queda_sin_datos_y_con_un_solo_filtro() {
        let hexadecimal: String = jpg_con_exif()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let indirecto = |d: &mut Document| d.add_object("DCTDecode");
        let casos: [(Object, Vec<u8>); 3] = [
            ("DCTDecode".into(), jpg_con_exif()),
            (
                vec!["ASCIIHexDecode".into(), "DCTDecode".into()].into(),
                hexadecimal.into_bytes(),
            ),
            (Object::Null, jpg_con_exif()),
        ];
        for (mut filtros, contenido) in casos {
            let (mut d, hoja, imagen) = con_imagen(filtros.clone(), contenido);
            if filtros.is_null() {
                filtros = indirecto(&mut d).into();
                d.get_object_mut(imagen)
                    .unwrap()
                    .as_stream_mut()
                    .unwrap()
                    .dict
                    .set("Filter", filtros);
            }
            assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO));

            limpio(&mut d, &[hoja]);

            let flujo = d.get_object(imagen).unwrap().as_stream().unwrap();
            assert_eq!(
                flujo.dict.get(b"Filter").unwrap().as_name().unwrap(),
                b"DCTDecode"
            );
            assert_eq!(flujo.content, jpg_sin_datos(&jpg_con_exif()).unwrap());
        }
    }

    #[test]
    fn la_foto_que_no_se_entiende_se_queda_como_estaba_y_hay_dudas() {
        let roto = b"no soy una foto".to_vec();
        let mal_puesto: Object = vec!["DCTDecode".into(), "ASCIIHexDecode".into()].into();
        for filtros in ["DCTDecode".into(), "JPXDecode".into(), mal_puesto] {
            let (mut d, hoja, imagen) = con_imagen(filtros, roto.clone());
            assert!(limpiar(&mut d, &[hoja], &Antes::default()).unwrap().dudas);
            assert_eq!(
                d.get_object(imagen).unwrap().as_stream().unwrap().content,
                roto
            );
            assert_eq!(una_revision(&mut d, 1), Ok(()));
        }

        let roto_con_datos = [b"xx".as_slice(), EXIF].concat();
        let (mut d, hoja, _) = con_imagen("DCTDecode".into(), roto_con_datos);
        limpiar(&mut d, &[hoja], &Antes::default()).unwrap();
        assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO));
    }

    #[test]
    fn el_jpeg_2000_queda_sin_datos_y_el_que_no_se_entiende_no_pasa() {
        let limpia = jp2::limpio_con(b"datos");
        let con_datos = [&limpia, XMP_DE_JP2].concat();
        let (mut d, hoja, id) = con_imagen("JPXDecode".into(), con_datos);
        assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO));
        limpio(&mut d, &[hoja]);
        let flujo = d.get_object(id).unwrap().as_stream().unwrap();
        assert_eq!(flujo.content, limpia);

        let sin_cajas = [b"\xff\x4f\xff\x51".as_slice(), XMP_DE_JP2].concat();
        let (mut d, hoja, _) = con_imagen("JPXDecode".into(), sin_cajas);
        assert!(limpiar(&mut d, &[hoja], &Antes::default()).unwrap().dudas);
        assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO));

        let sin_datos = jp2::imagen(b"datos");
        let (mut d, hoja, id) = con_imagen("JPXDecode".into(), sin_datos.clone());
        assert!(!limpiar(&mut d, &[hoja], &Antes::default()).unwrap().dudas);
        let flujo = d.get_object(id).unwrap().as_stream().unwrap();
        assert_eq!(flujo.content, sin_datos);
    }

    fn sana() -> (Document, ObjectId) {
        let mut d = Document::with_version("1.7");
        let hoja = pagina(&mut d, b"", Dictionary::new());
        cerrar(&mut d, &[hoja], Dictionary::new());
        (d, hoja)
    }

    #[test]
    fn revisar_rechaza_cada_cosa_que_no_debe_salir() {
        let (mut d, _) = sana();
        assert_eq!(una_revision(&mut d, 1), Ok(()));
        assert_eq!(una_revision(&mut d, 2), Err(QUEDO_ALGO));

        let culpables: Vec<Object> = vec![
            dictionary! { "Type" => "Page" }.into(),
            dictionary! { "Dentro" => vec![dictionary! { "Type" => "Page" }.into()] }.into(),
            dictionary! { "Subtype" => "Widget" }.into(),
            dictionary! { "Metadata" => 1 }.into(),
            dictionary! { "PieceInfo" => Dictionary::new() }.into(),
            Stream::new(dictionary! { "Type" => "Metadata" }, b"<x/>".to_vec()).into(),
            dictionary! { "S" => "JavaScript" }.into(),
            dictionary! { "S" => "Rendition", "JS" => texto("a()") }.into(),
            dictionary! { "JS" => texto("a()") }.into(),
            dictionary! { "JavaScript" => Dictionary::new() }.into(),
            Stream::new(dictionary! { "Filter" => "DCTDecode" }, jpg_con_exif()).into(),
            Stream::new(
                dictionary! { "Filter" => "DCTDecode" },
                jpg_de(&[&segmento_de(0xE1, b"http://ns.adobe.com/xap/1.0/\0<x/>")]),
            )
            .into(),
            Stream::new(
                dictionary! { "Filter" => "DCTDecode" },
                jpg_de(&[&segmento_de(0xE0, b"JFXX\0\x10mini")]),
            )
            .into(),
            Stream::new(
                dictionary! { "Filter" => "DCTDecode" },
                jpg_de(&[&segmento_de(0xE0, CON_MINIATURA)]),
            )
            .into(),
            Stream::new(dictionary! { "Filter" => "JPXDecode" }, XMP_DE_JP2.to_vec()).into(),
        ];
        for culpable in culpables {
            let (mut d, _) = sana();
            d.add_object(culpable.clone());
            assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO), "{culpable:?}");
        }
        let (mut d, _) = sana();
        let info = d.add_object(dictionary! { "Author" => texto("alguien") });
        d.trailer.set("Info", info);
        assert_eq!(una_revision(&mut d, 1), Err(QUEDO_ALGO));
        assert_eq!(revisar(b"%PDF-1.7\nbasura", 0), Err(QUEDO_ALGO));
    }

    #[test]
    fn revisar_no_confunde_nombres_de_estados() {
        let (mut d, _) = sana();
        let apariencia = forma(&mut d, None, b"");
        d.add_object(dictionary! { "JS" => apariencia, "JavaScript" => apariencia });
        assert_eq!(una_revision(&mut d, 1), Ok(()));
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "se mide con optimización")]
    fn cuarenta_mil_ligas_en_menos_de_dos_segundos() {
        let mut d = Document::with_version("1.7");
        let fuente = d.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        let recursos = d.add_object(dictionary! { "Font" => dictionary! { "F1" => fuente } });
        let ids: Vec<ObjectId> = (0..2000).map(|_| d.new_object_id()).collect();
        for (numero, &id) in ids.iter().enumerate() {
            let ligas: Vec<Object> = (1..=20)
                .map(|salto| {
                    let destino = ids[(numero + salto) % ids.len()];
                    d.add_object(dictionary! { "Subtype" => "Link", "Dest" => vec![destino.into(), "Fit".into()] }).into()
                })
                .collect();
            let contenido = flujo(&mut d, Dictionary::new(), b"BT /F1 12 Tf (texto) Tj ET");
            d.objects.insert(
                id,
                dictionary! { "Type" => "Page", "Contents" => contenido, "Annots" => ligas, "Resources" => recursos }.into(),
            );
        }
        cerrar(&mut d, &ids, Dictionary::new());
        let mitad = &ids[..1000];

        let inicio = std::time::Instant::now();
        let mut todas = d.clone();
        limpiar(&mut todas, &ids, &Antes::default()).unwrap();
        let limpiar_todas = inicio.elapsed();
        limpiar(&mut d, mitad, &Antes::default()).unwrap();
        let mut bytes = Vec::new();
        todas.save_modern(&mut bytes).unwrap();
        let inicio = std::time::Instant::now();
        assert_eq!(revisar(&bytes, ids.len()), Ok(()));
        println!(
            "limpiar 2000 páginas y 40000 ligas: {limpiar_todas:?}; revisar {} bytes: {:?}",
            bytes.len(),
            inicio.elapsed()
        );
        assert!(limpiar_todas.as_secs_f32() < 2.0);
        assert_eq!(anotaciones(&todas, ids[0]).len(), 20);
        assert!(anotaciones(&d, mitad[999]).is_empty());
    }
}
