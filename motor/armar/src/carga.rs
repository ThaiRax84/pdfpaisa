use crate::errores::{CON_CONTRASENA, DEMASIADO_GRANDE, NO_ES_PDF, Resultado};
use crate::lectura::{buscar, contiene, filtros, nombre, par, recorrer, resolver};
use crate::palabras::{Trozos, comentarios, en_blanco, es_regular, sin_escapes};
use lopdf::xref::{Xref, XrefEntry};
use lopdf::{
    DEFAULT_MAX_DECOMPRESSED_SIZE, DecompressError, Document, Error, LoadOptions, Object, ObjectId,
    ObjectStream,
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hint::black_box;
use std::ops::Range;

const CABEZA: &[u8] = b"%PDF-1.7\n";
// De sobra para lo que un `trailer` dice de una clave.
const LARGO_DE_UN_VALOR: usize = 4096;
// De sobra para `número generación obj`.
const LARGO_DE_UN_ENCABEZADO: usize = 64;
// Donde se busca el `startxref`: después puede venir basura.
const COLA: usize = 1024;
// Tope por si el archivo miente al decir cuántos objetos tiene.
const BYTES_POR_OBJETO: usize = 3300;
const VECES_LO_QUE_PESA: usize = 150;
// Para que muchos archivos chicos no pidan cada uno lo suyo.
const PEDIDO_MINIMO: usize = 4 << 20;

pub struct Cargado {
    pub documento: Document,
    /// Los flujos que no se pudo comprobar dónde acaban, y lo que otro lector quizá lee distinto.
    pub dudosos: HashSet<ObjectId>,
    /// Lo que se cita y está en el archivo, pero no se cargó como está escrito: otro lector quizá lo lee.
    pub perdidos: HashSet<ObjectId>,
    /// Si el catálogo que decía el archivo no sirvió y se usa otro.
    pub otro_catalogo: bool,
}

impl Cargado {
    /// También de lo que venga dentro, si alguno es un flujo de objetos.
    fn dudar_de(&mut self, ids: HashSet<ObjectId>) {
        for id in ids {
            let comprimidos = objetos_comprimidos(&self.documento, id).into_keys();
            let suyos: Vec<ObjectId> = comprimidos.chain([id]).collect();
            self.perdidos.extend(&suyos);
            self.dudosos.extend(suyos);
        }
    }
}

/// lopdf deja fuera, sin avisar, lo que el índice no encuentra: si está en los bytes, se abre con un índice hecho aquí.
pub fn cargar(bytes: &[u8]) -> Resultado<Cargado> {
    apartar(bytes);
    let mut primera = abrir(bytes);
    let mut anterior = match &primera {
        Ok(cargado) => Anterior::de(&cargado.documento),
        Err(CON_CONTRASENA | DEMASIADO_GRANDE) => return primera,
        Err(_) => Anterior::default(),
    };
    let con_indice = indice_en_su_lugar(bytes);
    let dicho = primera.as_ref().ok().map(|cargado| &cargado.documento);
    let dicho = dicho.filter(|documento| documento.xref_recovery.is_none());
    let base = buscar(bytes, b"%PDF-").unwrap_or(0);
    let bien_dicho = |documento| todo_en_su_lugar(&bytes[base..], documento);
    let sirve = dicho.is_some_and(bien_dicho);
    // Si el índice dice otra que la última, que es la que se toma al rehacerlo.
    let otra_que_la_ultima = |ultima: &Definicion| {
        dicho.map_or(con_indice, |documento| {
            let lugar = documento.reference_table.get(ultima.id.0);
            !matches!(lugar, Some(&XrefEntry::Normal { offset, .. })
                if offset as usize + base == ultima.lugar)
        })
    };
    let completa = anterior.hojas > 0 && anterior.faltan.is_empty() && con_indice;
    let sin_cargar = match &primera {
        Ok(cargado) if completa => citados_sin_cargar(&cargado.documento),
        _ => BTreeSet::new(),
    };
    if completa && sirve && sin_cargar.is_empty() {
        return primera;
    }
    let definiciones = definiciones(bytes);
    let mut fuera = if completa && sirve {
        HashSet::new()
    } else {
        fuera_de_lugar(bytes, &definiciones, sirve, otra_que_la_ultima)
    };
    // hayro no encuentra el que está anunciado con otra generación.
    fuera.extend(definiciones.iter().map(|una| una.id).filter(|id| {
        let entrada = dicho.and_then(|documento| documento.reference_table.get(id.0));
        matches!(entrada, Some(&XrefEntry::Normal { generation, .. }) if generation != id.1)
    }));
    if let Some(documento) = dicho.filter(|_| sirve) {
        let entradas = documento.reference_table.entries.iter();
        let comprimidos = entradas
            .filter(|(_, entrada)| matches!(entrada, XrefEntry::Compressed { .. }))
            .map(|(&numero, _)| numero);
        anterior.comprimidos = comprimidos.collect();
    }
    if completa {
        if let Ok(cargado) = &mut primera {
            // hayro lee también lo que el índice da por borrado.
            let escritos = definiciones.iter().map(|una| una.id);
            cargado.perdidos = escritos.filter(|id| sin_cargar.contains(id)).collect();
            cargado.dudar_de(fuera);
        }
        return primera;
    }
    if !con_indice {
        anterior.borrados = borrados_en(bytes, &definiciones);
        if let Ok(cargado) = &mut primera {
            let borrados = &anterior.borrados;
            let objetos = &mut cargado.documento.objects;
            objetos.retain(|id, _| !borrados.contains(&id.0));
        }
    }
    let hay = |una: &Definicion| anterior.faltan.contains(&una.id);
    let mut escritos = std::mem::take(&mut anterior.anunciados);
    escritos.extend(definiciones.iter().map(|una| una.id));
    let mut rehecho = true;
    let mut cargado = if anterior.hojas > 0 && !definiciones.iter().any(hay) {
        let primera = primera?;
        rehecho = !sirve;
        primera
    } else {
        // Se suelta antes de armar la copia: un escaneo grande no cabría tantas veces en la memoria.
        drop(primera);
        reconstruir(bytes, &anterior, definiciones).map_or_else(|| abrir(bytes), Ok)?
    };
    let faltan = faltan(&cargado.documento);
    cargado
        .dudosos
        .extend(con_un_perdido(&cargado.documento, &faltan));
    let raiz = raiz_de(&cargado.documento);
    let leida = |raiz: &ObjectId| cargado.documento.objects.contains_key(raiz);
    cargado.otro_catalogo = raiz != anterior.raiz.or(raiz) || !raiz.as_ref().is_some_and(leida);
    let sin_cargar = citados_sin_cargar(&cargado.documento);
    let perdidos = sin_cargar.intersection(&escritos).copied();
    cargado.perdidos.extend(perdidos);
    if rehecho {
        cargado.dudar_de(fuera);
    }
    Ok(cargado)
}

fn abrir(bytes: &[u8]) -> Resultado<Cargado> {
    let mut documento = Document::load_mem(bytes).map_err(clasificar)?;
    // lopdf carga sin descifrar el que pide contraseña y le deja puesto el /Encrypt.
    if documento.trailer.has(b"Encrypt") {
        return Err(CON_CONTRASENA);
    }
    // Las posiciones del índice cuentan desde la cabecera, que puede venir después de basura.
    let bytes = &bytes[buscar(bytes, b"%PDF-").unwrap_or(0)..];
    if documento.was_encrypted() && mal_descifrado(&documento, bytes) {
        return Err(CON_CONTRASENA);
    }
    let dudosos = revisar_flujos(&mut documento, bytes);
    Ok(Cargado {
        documento,
        dudosos,
        perdidos: HashSet::new(),
        otro_catalogo: false,
    })
}

fn clasificar(error: Error) -> i32 {
    match error {
        Error::InvalidPassword | Error::Decryption(_) | Error::UnsupportedSecurityHandler(_) => {
            CON_CONTRASENA
        }
        Error::Decompress(DecompressError::MemoryLimitExceeded { .. }) => DEMASIADO_GRANDE,
        _ => NO_ES_PDF,
    }
}

/// lopdf no sigue las referencias del diccionario de cifrado ni entiende el filtro `Crypt`: entrega basura.
fn mal_descifrado(documento: &Document, bytes: &[u8]) -> bool {
    let con_su_filtro = documento.objects.values().any(|objeto| {
        objeto.as_stream().is_ok_and(|flujo| {
            let filtros = filtros(documento, flujo).unwrap_or_default();
            filtros.iter().any(|filtro| filtro == b"Crypt") || sin_largo(documento, objeto)
        })
    });
    let cifrado = documento
        .encryption_state
        .as_ref()
        .and_then(|estado| estado.encrypt_object_id())
        .and_then(|id| match documento.reference_table.get(id.0) {
            Some(&XrefEntry::Normal { offset, .. }) => bytes.get(offset as usize..),
            _ => None,
        });
    let Some(cifrado) = cifrado else {
        return true;
    };
    let con_referencias = Trozos::de(cifrado)
        .map(|trozo| &cifrado[trozo])
        .take_while(|&trozo| trozo != b"endobj")
        .any(|trozo| trozo == b"R");
    con_su_filtro || con_referencias
}

/// Si lopdf dejó un flujo vacío por no saber su largo.
fn sin_largo(documento: &Document, objeto: &Object) -> bool {
    objeto.as_stream().is_ok_and(|flujo| {
        let largo = flujo.dict.get(b"Length");
        flujo.content.is_empty()
            && flujo.start_position.is_some()
            && !largo.is_ok_and(|largo| matches!(resolver(documento, largo), Object::Integer(0)))
    })
}

struct Escrito {
    inicio: usize,
    largo: Option<usize>,
}

impl Escrito {
    /// `cuerpo` va de lo que sigue a `obj` a donde acaba la palabra `stream`.
    fn tras(
        bytes: &[u8],
        cuerpo: Range<usize>,
        numero: impl Fn(ObjectId) -> Option<usize>,
    ) -> Self {
        Self {
            inicio: tras_renglon(bytes, cuerpo.end),
            largo: largo_dicho(&bytes[cuerpo], numero),
        }
    }

    fn en(bytes: &[u8], desde: usize, numero: impl Fn(ObjectId) -> Option<usize>) -> Option<Self> {
        let resto = &bytes[desde..];
        let palabra = Trozos::de(resto)
            .find(|trozo| matches!(&resto[trozo.clone()], b"stream" | b"endobj"))?;
        (resto[palabra.clone()] == *b"stream")
            .then(|| Self::tras(bytes, desde..desde + palabra.end, numero))
    }

    fn fin_dicho(&self, bytes: &[u8]) -> Option<usize> {
        let fin = self.inicio.checked_add(self.largo?)?;
        let sigue = bytes.get(tras_renglon(bytes, fin)..)?;
        sigue.starts_with(b"endstream").then_some(fin)
    }

    /// Un lector que cree un largo corto no ve los bytes que siguen, si no son solo espacio.
    fn dice_menos(&self, bytes: &[u8], fin: usize) -> bool {
        let sobra = self
            .largo
            .and_then(|largo| bytes.get(self.inicio.checked_add(largo)?..fin));
        sobra.is_some_and(|sobra| !en_blanco(sobra))
    }

    /// Es seguro solo si lo que encontró es su propio final.
    fn fin_a_la_vista(&self, bytes: &[u8]) -> (usize, bool) {
        let inicio = self.inicio;
        let mut desde = inicio;
        let mut fin_del_objeto = None;
        let posible = |a, b| ((a == b'e') & (b == b'n')) | ((a == b'o') & (b == b'b'));
        while let Some(aqui) = par(bytes, desde, posible) {
            let resto = &bytes[aqui..];
            desde = aqui + 1;
            if resto.starts_with(b"endstream") {
                // Tras un `endobj` puede ser que ese estuviera dentro del contenido.
                let suyo = (antes_del_renglon(&bytes[..aqui], inicio), true);
                return fin_del_objeto.map_or(suyo, |fin| (fin, false));
            }
            if resto.starts_with(b"endobj") && fin_del_objeto.is_none() {
                fin_del_objeto = Some(antes_del_renglon(&bytes[..aqui], inicio));
            }
            if resto.starts_with(b"obj")
                && let Some((_, antes)) = identidad(&bytes[inicio..aqui])
            {
                let del_otro = (inicio + antes.trim_ascii_end().len(), false);
                return fin_del_objeto.map_or(del_otro, |fin| (fin, true));
            }
        }
        (
            fin_del_objeto.unwrap_or(bytes.len()),
            fin_del_objeto.is_some(),
        )
    }
}

/// El `/Length` de un diccionario; `numero` da el que está escrito aparte.
fn largo_dicho(diccionario: &[u8], numero: impl Fn(ObjectId) -> Option<usize>) -> Option<usize> {
    let mut abiertos = 0_usize;
    let mut en_el_largo = false;
    let mut dicho = Vec::new();
    for trozo in Trozos::de(diccionario) {
        let escrito = &diccionario[trozo];
        let es_el_largo = abiertos == 1 && sin_escapes(escrito) == b"/Length";
        match escrito {
            b"<<" => abiertos += 1,
            b">>" => abiertos = abiertos.saturating_sub(1),
            _ if es_el_largo => dicho.clear(),
            _ if en_el_largo && es_regular(escrito[0]) => {
                dicho.push(escrito);
                continue;
            }
            _ => {}
        }
        en_el_largo = es_el_largo;
    }
    match dicho.as_slice() {
        [id, generacion, b"R", ..] => numero((
            numero_inicial(id)?.try_into().ok()?,
            numero_inicial(generacion)?.try_into().ok()?,
        )),
        dicho => {
            let escrito = dicho.first()?;
            numero_inicial(escrito.strip_prefix(b"+").unwrap_or(escrito))
        }
    }
}

fn tras_renglon(bytes: &[u8], desde: usize) -> usize {
    let resto = bytes.get(desde..).unwrap_or_default();
    let espacios = resto
        .iter()
        .take_while(|&&byte| matches!(byte, b' ' | b'\t'));
    let espacios = espacios.count();
    match &resto[espacios..] {
        [b'\r', b'\n', ..] => desde + espacios + 2,
        [b'\r' | b'\n', ..] => desde + espacios + 1,
        _ => desde,
    }
}

fn antes_del_renglon(datos: &[u8], inicio: usize) -> usize {
    let datos = datos.strip_suffix(b"\n").unwrap_or(datos);
    let datos = datos.strip_suffix(b"\r").unwrap_or(datos);
    datos.len().max(inicio)
}

/// lopdf cree el largo aunque pase por encima de otro objeto, y deja el flujo vacío si no lo sabe.
fn revisar_flujos(documento: &mut Document, bytes: &[u8]) -> HashSet<ObjectId> {
    let lugares = lugares_del_indice(&documento.reference_table);
    let mut dudosos = HashSet::new();
    // Al revés, para que de un objeto que traen varios flujos quede el último.
    for &lugar in lugares.iter().rev() {
        let Some((id, escrito)) = flujo_en(documento, bytes, lugar) else {
            continue;
        };
        let inicio = escrito.inicio;
        let sin_pasar_por_otro = |fin: &usize| {
            let mut dentro = lugares.range(inicio..*fin);
            !dentro.any(|&otro| objeto_en(bytes, otro).is_some())
        };
        let dicho = escrito.fin_dicho(bytes).filter(sin_pasar_por_otro);
        // Lo ya descifrado no se puede cortar: sus bytes no son los del archivo.
        if documento.was_encrypted() {
            dudosos.extend(dicho.is_none().then_some(id));
            continue;
        }
        let indice = Some(documento.xref_start).filter(|&indice| indice > inicio);
        let a_la_vista = || escrito.fin_a_la_vista(&bytes[..indice.unwrap_or(bytes.len())]);
        let (fin, seguro) = dicho.map_or_else(a_la_vista, |fin| (fin, true));
        let dudoso = !seguro || escrito.dice_menos(bytes, fin);
        dudosos.extend(dudoso.then_some(id));
        poner_contenido(documento, id, &bytes[inicio..fin]);
    }
    dudosos
}

fn lugares_del_indice(indice: &Xref) -> BTreeSet<usize> {
    let entradas = indice.entries.values();
    entradas
        .filter_map(|entrada| match entrada {
            XrefEntry::Normal { offset, .. } => Some(*offset as usize),
            _ => None,
        })
        .collect()
}

/// El flujo que lopdf cargó de ese lugar, como está escrito.
fn flujo_en(documento: &Document, bytes: &[u8], lugar: usize) -> Option<(ObjectId, Escrito)> {
    let (id, desde) = objeto_en(bytes, lugar)?;
    documento.get_object(id).ok()?.as_stream().ok()?;
    let escrito = Escrito::en(bytes, desde, |id| largo_aparte(documento, id))?;
    Some((id, escrito))
}

fn largo_aparte(documento: &Document, id: ObjectId) -> Option<usize> {
    usize::try_from(documento.get_object(id).ok()?.as_i64().ok()?).ok()
}

fn objeto_en(bytes: &[u8], lugar: usize) -> Option<(ObjectId, usize)> {
    let resto = bytes.get(lugar..)?;
    let mut trozos = Trozos::de(resto);
    let numero = numero_inicial(&resto[trozos.next()?])?.try_into().ok()?;
    let generacion = numero_inicial(&resto[trozos.next()?])?.try_into().ok()?;
    let palabra = trozos.next()?;
    (resto[palabra.clone()] == *b"obj").then_some(((numero, generacion), lugar + palabra.end))
}

/// Cambia el contenido que cargó lopdf si no es ese, y agrega los objetos que traía y no se vieron.
fn poner_contenido(documento: &mut Document, id: ObjectId, contenido: &[u8]) {
    match documento.get_object_mut(id) {
        Ok(Object::Stream(flujo)) if flujo.content.len() != contenido.len() => {
            flujo.set_content(contenido.to_vec());
        }
        _ => return,
    }
    for (miembro, objeto) in objetos_comprimidos(documento, id) {
        if !borrado(&documento.reference_table, miembro) {
            documento.objects.entry(miembro).or_insert(objeto);
        }
    }
}

fn objetos_comprimidos(documento: &Document, flujo: ObjectId) -> BTreeMap<ObjectId, Object> {
    match documento.get_object(flujo) {
        Ok(Object::Stream(flujo)) if flujo.dict.has_type(b"ObjStm") => {
            ObjectStream::new_with_limit(flujo, Some(DEFAULT_MAX_DECOMPRESSED_SIZE))
                .map(|leido| leido.objects)
                .unwrap_or_default()
        }
        _ => BTreeMap::new(),
    }
}

/// El navegador entrega la memoria de 64 KB en 64 KB: con miles de objetos se iba el tiempo en eso.
fn apartar(bytes: &[u8]) {
    let objetos = indice_anunciado(bytes).and_then(|indice| {
        let dicho = &indice[buscar(indice, b"/Size")? + 5..];
        numero_inicial(dicho.trim_ascii_start())
    });
    let de_objetos = objetos.unwrap_or(0).saturating_mul(BYTES_POR_OBJETO);
    let tope = bytes.len().saturating_mul(VECES_LO_QUE_PESA);
    let todo = bytes.len().saturating_add(de_objetos.min(tope));
    let mut espacio = Vec::<u8>::new();
    // Si no cabe se irá pidiendo de a poco: no es un error.
    let _ = espacio.try_reserve_exact(todo.max(PEDIDO_MINIMO));
    // Sin esto el compilador puede quitar el pedido, porque nadie usa el espacio.
    black_box(espacio);
}

/// Si el PDF dice bien dónde está su índice. Si no, lopdf lo adivina y no sabe qué se borró.
fn indice_en_su_lugar(bytes: &[u8]) -> bool {
    indice_anunciado(bytes).is_some_and(|indice| {
        let mut palabras = Trozos::de(&indice[..indice.len().min(LARGO_DE_UN_VALOR)]);
        let tercera = palabras.nth(2).map(|palabra| &indice[palabra]);
        indice.starts_with(b"xref") || tercera == Some(b"obj")
    })
}

/// Si cada entrada lleva a su objeto. Con una mala, hayro deja de creerle al índice entero.
fn todo_en_su_lugar(bytes: &[u8], documento: &Document) -> bool {
    let entradas = &documento.reference_table.entries;
    entradas.iter().all(|(&numero, entrada)| {
        let &XrefEntry::Normal { offset, generation } = entrada else {
            return true;
        };
        let escrito = bytes.get(offset as usize..).unwrap_or_default();
        let escrito = &escrito[..escrito.len().min(LARGO_DE_UN_ENCABEZADO)];
        let mut palabras = Trozos::de(escrito).map(|trozo| &escrito[trozo]);
        palabras.next().and_then(numero_inicial) == Some(numero as usize)
            && palabras.next().and_then(numero_inicial) == Some(generation.into())
            && palabras.next() == Some(b"obj")
    })
}

fn indice_anunciado(bytes: &[u8]) -> Option<&[u8]> {
    let bytes = &bytes[buscar(bytes, b"%PDF-")?..];
    let cola = &bytes[bytes.len().saturating_sub(COLA)..];
    let anuncio = cola.windows(9).rposition(|nueve| nueve == b"startxref")?;
    let lugar = numero_inicial(cola[anuncio + 9..].trim_ascii_start())?;
    Some(bytes.get(lugar..)?.trim_ascii_start())
}

fn numero_inicial(datos: &[u8]) -> Option<usize> {
    let fin = datos.iter().position(|byte| !byte.is_ascii_digit());
    let cifras = &datos[..fin.unwrap_or(datos.len())];
    std::str::from_utf8(cifras).ok()?.parse().ok()
}

/// Sin contar lo que se volvió a definir después del último índice.
fn borrados_en(bytes: &[u8], definiciones: &[Definicion]) -> HashSet<u32> {
    let mut lugar = None;
    let mut desde = 0;
    while let Some(aqui) = buscar(&bytes[desde..], b"xref") {
        desde += aqui + 4;
        if !bytes[..desde - 4].ends_with(b"start") {
            lugar = Some(desde - 4);
        }
    }
    let flujos = definiciones.iter().filter(|una| {
        let cuerpo = &bytes[una.cuerpo.clone()];
        contiene(&cuerpo[..cuerpo.len().min(LARGO_DE_UN_VALOR)], b"/XRef")
    });
    let Some(lugar) = flujos.map(|una| una.lugar).chain(lugar).max() else {
        return HashSet::new();
    };
    let base = buscar(&bytes[..lugar], b"%PDF-");
    let cabeza = if base.is_some() { b"" } else { CABEZA };
    let anuncio = cabeza.len() + lugar - base.unwrap_or(0);
    let anuncio = format!("\nstartxref\n{anuncio}\n%%EOF\n");
    let copia = [cabeza, bytes, anuncio.as_bytes()].concat();
    // Si no es estricto y el árbol no se lee, lopdf rehace el índice y no dice qué se borró.
    let estricto = LoadOptions {
        strict: true,
        ..LoadOptions::default()
    };
    let leido = Document::load_mem_with_options(&copia, estricto);
    let Ok(documento) = leido.or_else(|_| Document::load_mem(&copia)) else {
        return HashSet::new();
    };
    let mut borrados = Anterior::de(&documento).borrados;
    for una in definiciones.iter().filter(|una| una.lugar > lugar) {
        borrados.remove(&una.id.0);
    }
    borrados
}

/// Si el índice dice que ese objeto ya no existe: quien editó el PDF lo quitó.
fn borrado(indice: &Xref, id: ObjectId) -> bool {
    match indice.get(id.0) {
        Some(XrefEntry::Free | XrefEntry::UnusableFree) => true,
        Some(&XrefEntry::Normal { generation, .. }) => generation != id.1,
        Some(XrefEntry::Compressed { .. }) => id.1 != 0,
        None => false,
    }
}

/// Lo que se cita y no se cargó. lopdf quita el diccionario de cifrado después de usarlo.
fn citados_sin_cargar(documento: &Document) -> BTreeSet<ObjectId> {
    let cifrado = documento.encryption_state.as_ref();
    let cifrado = cifrado.and_then(|estado| estado.encrypt_object_id());
    let mut faltan = BTreeSet::new();
    recorrer(documento.objects.values(), |objeto| {
        if let &Object::Reference(id) = objeto
            && !documento.objects.contains_key(&id)
            && cifrado != Some(id)
        {
            faltan.insert(id);
        }
    });
    faltan
}

/// Sin contar lo que quitó quien editó el PDF.
fn faltan(documento: &Document) -> BTreeSet<ObjectId> {
    let mut faltan = citados_sin_cargar(documento);
    faltan.retain(|&id| !borrado(&documento.reference_table, id));
    faltan
}

#[derive(Default)]
struct Anterior {
    hojas: usize,
    faltan: BTreeSet<ObjectId>,
    /// Los que faltan aunque están en el índice.
    anunciados: BTreeSet<ObjectId>,
    borrados: HashSet<u32>,
    /// Los que el índice manda buscar en un flujo de objetos.
    comprimidos: HashSet<u32>,
    raiz: Option<ObjectId>,
}

impl Anterior {
    fn de(documento: &Document) -> Self {
        let indice = &documento.reference_table;
        // En un índice corrido, el que se da por libre puede estar cargado por la entrada de otro.
        let cargados: HashSet<u32> = documento.objects.keys().map(|id| id.0).collect();
        let borrados = indice
            .entries
            .iter()
            .filter(|(numero, entrada)| {
                matches!(entrada, XrefEntry::Free | XrefEntry::UnusableFree)
                    && !cargados.contains(numero)
            })
            .map(|(&numero, _)| numero)
            .collect();
        let faltan = faltan(documento);
        let anunciados = faltan.iter().copied();
        Self {
            hojas: documento.page_iter().count(),
            anunciados: anunciados.filter(|id| indice.get(id.0).is_some()).collect(),
            faltan,
            borrados,
            comprimidos: HashSet::new(),
            raiz: raiz_de(documento),
        }
    }
}

fn raiz_de(documento: &Document) -> Option<ObjectId> {
    let raiz = documento.trailer.get(b"Root");
    raiz.and_then(Object::as_reference).ok()
}

struct Definicion {
    id: ObjectId,
    lugar: usize,
    cuerpo: Range<usize>,
}

fn definiciones(bytes: &[u8]) -> Vec<Definicion> {
    let numeros = numeros_sueltos(bytes);
    let mut definiciones: Vec<Definicion> = Vec::new();
    let mut desde = 0;
    let mut fin_del_flujo = 0;
    let objeto_o_flujo = |a, b| ((a == b'o') & (b == b'b')) | ((a == b's') & (b == b't'));
    while let Some(aqui) = par(bytes, desde, objeto_o_flujo) {
        let resto = &bytes[aqui..];
        desde = aqui + 1;
        if resto.starts_with(b"stream") && bytes[..aqui].trim_ascii_end().ends_with(b">>") {
            // Adentro puede haber otro PDF, con sus propios objetos.
            let cuerpo = definiciones.last().map_or(aqui, |una| una.cuerpo.start);
            let numero = |id| numeros.get(&id).copied();
            let escrito = Escrito::tras(bytes, cuerpo.max(fin_del_flujo)..aqui + 6, numero);
            let dicho = escrito.fin_dicho(bytes);
            fin_del_flujo = dicho.unwrap_or_else(|| escrito.fin_a_la_vista(bytes).0);
            desde = fin_del_flujo;
        } else if resto.starts_with(b"obj")
            && !resto.get(3).is_some_and(u8::is_ascii_alphanumeric)
            && let Some((id, margen)) = encabezado(&bytes[fin_del_flujo..aqui])
        {
            let lugar = fin_del_flujo + margen;
            if let Some(anterior) = definiciones.last_mut() {
                anterior.cuerpo.end = lugar;
            }
            definiciones.push(Definicion {
                id,
                lugar,
                cuerpo: aqui + 3..bytes.len(),
            });
        }
    }
    definiciones
}

/// Los objetos que son solo un número: ahí puede estar el largo de un flujo.
fn numeros_sueltos(bytes: &[u8]) -> HashMap<ObjectId, usize> {
    lugares_de_objeto(bytes)
        .filter_map(|aqui| {
            let numero = numero_inicial(bytes[aqui + 3..].trim_ascii_start())?;
            let (id, _) = encabezado(&bytes[..aqui])?;
            Some((id, numero))
        })
        .collect()
}

/// Solo valen al principio de un renglón o después de otro objeto: en medio de un texto no definen nada.
fn encabezado(antes: &[u8]) -> Option<(ObjectId, usize)> {
    let (id, resto) = identidad(antes)?;
    let margen = resto.trim_ascii_end();
    let en_su_lugar = margen.is_empty()
        || margen.ends_with(b"endobj")
        || resto[margen.len()..]
            .iter()
            .any(|byte| matches!(byte, b'\n' | b'\r'));
    en_su_lugar.then_some((id, resto.len()))
}

fn identidad(antes: &[u8]) -> Option<(ObjectId, &[u8])> {
    let (generacion, resto) = numero_al_final(antes.trim_ascii_end())?;
    let sin_espacio = resto.trim_ascii_end();
    let (numero, antes) = numero_al_final(sin_espacio)?;
    (sin_espacio.len() < resto.len() && numero > 0)
        .then_some(((numero, generacion.try_into().ok()?), antes))
}

fn numero_al_final(datos: &[u8]) -> Option<(u32, &[u8])> {
    let cifras = datos
        .iter()
        .rev()
        .take(10)
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let (resto, numero) = datos.split_at(datos.len() - cifras);
    let numero = std::str::from_utf8(numero).ok()?.parse().ok()?;
    Some((numero, resto))
}

/// `None` si la copia no quedó mejor que lo que había.
fn reconstruir(
    bytes: &[u8],
    anterior: &Anterior,
    definiciones: Vec<Definicion>,
) -> Option<Cargado> {
    let ultimas: BTreeMap<u32, Definicion> = definiciones
        .into_iter()
        .filter(|una| !anterior.borrados.contains(&una.id.0))
        .map(|una| (una.id.0, una))
        .collect();
    let raices: Vec<ObjectId> = valores(bytes, b"/Root")
        .into_iter()
        .rev()
        .filter_map(referencia)
        .collect();
    let raiz = anterior.raiz.filter(|_| anterior.hojas > 0);
    let raiz = raiz.or_else(|| raices.first().copied());
    let mut copia = [CABEZA, bytes].concat();
    let indice = indice(&copia, anterior, &ultimas, raiz);
    let largo = copia.len();
    copia.extend_from_slice(&indice);
    let mut cargado = abrir(&copia).ok()?;
    let documento = &cargado.documento;

    // Sin el `trailer` que lo decía, un cifrado se leería como basura.
    let quedo_cifrado = |objeto: &Object| {
        let cifrado = objeto
            .as_dict()
            .ok()
            .filter(|de| de.has(b"O") && de.has(b"U"));
        cifrado.is_some_and(|de| nombre(documento, de, b"Filter") == Some(b"Standard"))
    };
    if !documento.was_encrypted() && documento.objects.values().any(quedo_cifrado) {
        return None;
    }

    let sin_cargar: Vec<&Definicion> = ultimas
        .values()
        .filter(|una| !documento.objects.contains_key(&una.id))
        .collect();
    let faltan_aun = faltan(documento);
    if sin_cargar.iter().any(|una| faltan_aun.contains(&una.id)) {
        // Enmendar borra el largo de cada flujo: antes se compara con lo que trae.
        let dice_menos = |una: &Definicion| {
            let desde = CABEZA.len() + una.cuerpo.start;
            Escrito::en(&copia, desde, |id| largo_aparte(documento, id)).is_some_and(|escrito| {
                escrito.fin_dicho(&copia).is_none()
                    && escrito.dice_menos(&copia, escrito.fin_a_la_vista(&copia).0)
            })
        };
        let cortos: Vec<ObjectId> = sin_cargar
            .iter()
            .filter(|una| dice_menos(una))
            .map(|una| una.id)
            .collect();
        let mut cambiados = Vec::new();
        for una in sin_cargar {
            let cuerpo = CABEZA.len() + una.cuerpo.start..CABEZA.len() + una.cuerpo.end;
            cambiados.extend(enmendar(&mut copia[..largo][cuerpo]).then_some(una.id));
        }
        if let Ok(enmendado) = abrir(&copia) {
            cargado = enmendado;
            cargado.dudosos.extend(cortos);
            cargado.dudosos.extend(&cambiados);
            cargado.perdidos.extend(cambiados);
        }
    }

    let documento = &mut cargado.documento;
    let cambiados = poner_los_mas_nuevos(documento, anterior, &ultimas);
    cargado.dudosos.extend(&cambiados);
    cargado.perdidos.extend(cambiados);
    let documento = &mut cargado.documento;
    let mut catalogos: Vec<ObjectId> = documento
        .objects
        .iter()
        .filter(|(_, objeto)| matches!(objeto.type_name(), Ok(b"Catalog")))
        .map(|(&id, _)| id)
        .collect();
    catalogos.sort_by_key(|id| std::cmp::Reverse(ultimas.get(&id.0).map(|una| una.lugar)));
    for raiz in raiz.into_iter().chain(raices).chain(catalogos) {
        documento.trailer.set("Root", raiz);
        let hojas = documento.page_iter().count();
        if hojas > 0 {
            return (hojas >= anterior.hojas).then_some(cargado);
        }
    }
    None
}

/// Sin un índice, el largo de ese flujo pudo pasarle por encima al objeto citado que no está.
fn con_un_perdido(documento: &Document, perdidos: &BTreeSet<ObjectId>) -> Vec<ObjectId> {
    if perdidos.is_empty() {
        return Vec::new();
    }
    let trae = |contenido: &[u8]| {
        lugares_de_objeto(contenido)
            .filter_map(|aqui| identidad(&contenido[..aqui]))
            .any(|(id, _)| perdidos.contains(&id))
    };
    let flujos = documento.objects.iter();
    flujos
        .filter(|(_, objeto)| objeto.as_stream().is_ok_and(|flujo| trae(&flujo.content)))
        .map(|(&id, _)| id)
        .collect()
}

/// Dónde está cada `obj` que no es parte de otra palabra.
fn lugares_de_objeto(bytes: &[u8]) -> impl Iterator<Item = usize> {
    let mut desde = 0;
    std::iter::from_fn(move || {
        loop {
            let aqui = par(bytes, desde, |a, b| (a == b'o') & (b == b'b'))?;
            desde = aqui + 1;
            let sigue = bytes[aqui..].strip_prefix(b"obj");
            if sigue.is_some_and(|sigue| !sigue.first().is_some_and(u8::is_ascii_alphanumeric)) {
                return Some(aqui);
            }
        }
    })
}

fn indice(
    copia: &[u8],
    anterior: &Anterior,
    ultimas: &BTreeMap<u32, Definicion>,
    raiz: Option<ObjectId>,
) -> Vec<u8> {
    let mut entradas: BTreeMap<u32, String> = anterior
        .borrados
        .iter()
        .map(|&numero| (numero, format!("{numero} 1\n0000000000 65535 f \n")))
        .collect();
    entradas.extend(ultimas.values().map(|una| {
        let (numero, generacion) = una.id;
        let lugar = CABEZA.len() + una.lugar;
        (
            numero,
            format!("{numero} 1\n{lugar:010} {generacion:05} n \n"),
        )
    }));
    let total = entradas.keys().next_back().map_or(1, |&n| u64::from(n) + 1);
    let mut indice = format!("\nxref\n0 0\n{}", String::from_iter(entradas.into_values()));
    indice += &format!("trailer\n<< /Size {total}");
    if let Some((numero, generacion)) = raiz {
        indice += &format!(" /Root {numero} {generacion} R");
    }
    let mut indice = indice.into_bytes();
    if let Some(cifrado) = valores(copia, b"/Encrypt").pop() {
        indice.extend([b" /Encrypt ", cifrado].concat());
        let mut identidades = valores(copia, b"/ID").into_iter().rev();
        if let Some(identidad) = identidades.find(|valor| valor.starts_with(b"[")) {
            indice.extend([b" /ID ", identidad].concat());
        }
    }
    indice.extend(format!(" >>\nstartxref\n{}\n%%EOF\n", copia.len() + 1).bytes());
    indice
}

/// Lo que sigue a cada aparición de `clave`: una lista, un diccionario o una referencia.
fn valores<'a>(bytes: &'a [u8], clave: &[u8]) -> Vec<&'a [u8]> {
    let mut valores = Vec::new();
    let mut resto = bytes;
    while let Some(aqui) = buscar(resto, clave) {
        resto = &resto[aqui + clave.len()..];
        if resto.first().is_some_and(|&byte| es_regular(byte)) {
            continue;
        }
        let cerca = &resto[..resto.len().min(LARGO_DE_UN_VALOR)];
        let mut abiertos = 0_usize;
        for (cuantos, trozo) in (1..).zip(Trozos::de(cerca)) {
            match &cerca[trozo.clone()] {
                b"<<" | b"[" => abiertos += 1,
                b">>" | b"]" => abiertos = abiertos.saturating_sub(1),
                _ => {}
            }
            // Una referencia son tres palabras.
            if abiertos == 0 && (cuantos == 3 || !cerca[trozo.start].is_ascii_alphanumeric()) {
                valores.push(cerca[..trozo.end].trim_ascii());
                break;
            }
        }
    }
    valores
}

fn referencia(escrita: &[u8]) -> Option<ObjectId> {
    let mut partes = std::str::from_utf8(escrita).ok()?.split_ascii_whitespace();
    let id = (partes.next()?.parse().ok()?, partes.next()?.parse().ok()?);
    (partes.next() == Some("R")).then_some(id)
}

/// lopdf lo deja fuera entero, y los visores se lo saltan, si hay palabras sueltas entre las claves o el largo no cuadra.
/// Dice si le quitó algo que cada lector pudo entender a su modo.
fn enmendar(cuerpo: &mut [u8]) -> bool {
    let mut borrar: Vec<Range<usize>> = Vec::new();
    let mut largo: Vec<Range<usize>> = Vec::new();
    let mut en_el_largo = false;
    let mut fin_del_anterior = 0;
    let mut listas = 0;
    let mut falta_el_valor = false;
    let mut raro = false;
    for trozo in Trozos::de(cuerpo) {
        let escrito = &cuerpo[trozo.clone()];
        // Lo que no es ni un trozo: un comentario, o un `)` que no cierra nada.
        let entre = fin_del_anterior..trozo.start;
        let con_tinta = |donde: Range<usize>| {
            let bytes = cuerpo[donde].iter();
            bytes.filter(|&&byte| !en_blanco(&[byte])).count()
        };
        let de_comentarios: usize = comentarios(cuerpo, entre.clone()).map(con_tinta).sum();
        raro |= con_tinta(entre.clone()) > de_comentarios;
        borrar.push(entre);
        fin_del_anterior = trozo.end;
        if !es_regular(escrito[0]) {
            match escrito {
                b"[" => listas += 1,
                b"]" => listas -= 1,
                _ => {}
            }
            falta_el_valor = escrito[0] == b'/' && !falta_el_valor;
            en_el_largo = escrito == b"/Length";
            if en_el_largo {
                largo.push(trozo);
            }
            continue;
        }
        match escrito {
            b"endobj" => break,
            b"stream" => {
                borrar.append(&mut largo);
                break;
            }
            _ if en_el_largo => {
                raro |= escrito != b"R" && escrito.iter().any(u8::is_ascii_alphabetic);
                largo.push(trozo);
            }
            b"true" | b"false" | b"null" | b"R" => {}
            _ if escrito[0].is_ascii_alphabetic() => {
                // hayro se la salta donde iría una clave, si no parece el principio de `null`, `true` o `false`.
                raro |= listas > 0 || falta_el_valor || matches!(escrito[0], b'n' | b't' | b'f');
                borrar.push(trozo);
                continue;
            }
            _ => {}
        }
        falta_el_valor = false;
    }
    for trozo in borrar {
        cuerpo[trozo].fill(b' ');
    }
    raro
}

/// Lo que no todos ven si aquí se rehizo el índice. hayro usa el último que se anuncia si le sirve, y ahí no
/// está lo que viene después, lo que da por borrado ni qué versión toma aquí. Si no le sirve, busca hasta
/// dentro de los flujos y se queda con la última.
fn fuera_de_lugar(
    bytes: &[u8],
    definiciones: &[Definicion],
    sirve: bool,
    vale_otra: impl Fn(&Definicion) -> bool,
) -> HashSet<ObjectId> {
    let anuncio = ultimo(bytes, b"startxref");
    let borrados = borrados_en(bytes, definiciones);
    let mut versiones: HashMap<ObjectId, (&[u8], bool, &Definicion)> = HashMap::new();
    let mut fuera = HashSet::new();
    for una in definiciones {
        let cuerpo = &bytes[una.cuerpo.clone()];
        let cuerpo = &cuerpo[..ultimo(cuerpo, b"endobj").unwrap_or(cuerpo.len())];
        let suyas = versiones.entry(una.id).or_insert((cuerpo, false, una));
        suyas.1 |= suyas.0 != cuerpo;
        suyas.2 = una;
        let despues = anuncio.is_some_and(|anuncio| una.lugar > anuncio);
        if despues || borrados.contains(&una.id.0) {
            fuera.insert(una.id);
        }
    }
    if !sirve {
        let vistos: HashSet<usize> = definiciones.iter().map(|una| una.cuerpo.start).collect();
        let sin_ver = lugares_de_objeto(bytes).filter(|aqui| !vistos.contains(&(aqui + 3)));
        fuera.extend(sin_ver.filter_map(|aqui| {
            let (id, _) = identidad(&bytes[..aqui])?;
            let tapada = versiones.get(&id).is_some_and(|suyas| suyas.2.lugar > aqui);
            (!tapada).then_some(id)
        }));
    }
    let distintas = versiones.into_values().filter(|&(_, varias, _)| varias);
    let ultimas = distintas.map(|(_, _, ultima)| ultima);
    fuera.extend(ultimas.filter(|una| vale_otra(una)).map(|una| una.id));
    fuera
}

fn ultimo(bytes: &[u8], palabra: &[u8]) -> Option<usize> {
    bytes
        .windows(palabra.len())
        .rposition(|parte| parte == palabra)
}

/// Un objeto puede estar definido suelto y en varios flujos de objetos: manda el último del archivo.
/// Devuelve los que también están sueltos: para hayro mandan esos, si el índice no dice otra cosa.
fn poner_los_mas_nuevos(
    documento: &mut Document,
    anterior: &Anterior,
    ultimas: &BTreeMap<u32, Definicion>,
) -> Vec<ObjectId> {
    let mut cambiados = Vec::new();
    let mut por_lugar: Vec<&Definicion> = ultimas.values().collect();
    por_lugar.sort_by_key(|una| una.lugar);
    for flujo in por_lugar {
        for (id, objeto) in objetos_comprimidos(documento, flujo.id) {
            let hay_otro = ultimas
                .get(&id.0)
                .is_some_and(|otra| otra.lugar > flujo.lugar);
            if !hay_otro && !anterior.borrados.contains(&id.0) {
                documento.objects.insert(id, objeto);
                let suelto = ultimas.contains_key(&id.0);
                let dicho = anterior.comprimidos.contains(&id.0);
                cambiados.extend((suelto && !dicho).then_some(id));
            }
        }
    }
    cambiados
}

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use crate::casos::{agregar, escribir};
    use crate::documento::pruebas::{abrir, bytes, cifrado};
    use crate::errores::SIN_PAGINAS;
    use crate::lectura::completo;
    use lopdf::{Dictionary, dictionary};

    pub const HOJA: [&str; 3] = [
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
        "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n",
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents 4 0 R /Annots [5 0 R] >>\nendobj\n",
    ];
    pub const CONTENIDO: &str = "4 0 obj\n<< /Length 7 >>\nstream\n(uno)Tj\nendstream\nendobj\n";
    const NOTA: &str = "5 0 obj\n<< /Subtype /Text >>\nendobj\n";

    fn documento(bytes: &[u8]) -> Document {
        cargar(bytes).unwrap().documento
    }

    fn contenido(documento: &Document, numero: u32) -> String {
        let flujo = documento.get_object((numero, 0)).unwrap().as_stream();
        let leido = completo(documento, flujo.unwrap()).unwrap();
        String::from_utf8(leido.into_owned()).unwrap()
    }

    #[test]
    fn un_flujo_sin_su_largo_llega_hasta_donde_acaba() {
        let casos = [
            ("<< >>\nstream\n(uno)Tj\nendstream\nendobj\n", "(uno)Tj"),
            (
                "<< /Length 19 0 R >>\nstream\r\n(uno)Tj\r\nendstream\nendobj\n",
                "(uno)Tj",
            ),
            ("<< /Length (x) >>\nstream\n(uno)Tj\nendobj\n", "(uno)Tj"),
            ("<< /Length 0 >>\nstream\n\nendstream\nendobj\n", ""),
        ];
        for (flujo, esperado) in casos {
            let flujo = format!("4 0 obj\n{flujo}");
            let pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], &flujo, NOTA]);
            for basura in ["", "basura\n"] {
                let documento = documento(format!("{basura}{pdf}").as_bytes());
                assert_eq!(contenido(&documento, 4), esperado, "{flujo}");
            }
        }
    }

    #[test]
    fn un_largo_que_no_llega_al_final_del_flujo_da_dudas() {
        let corto = "4 0 obj\n<< /Length 7 >>\nstream\n(uno)Tj%oculto\nendstream\nendobj\n";
        let largo = "6 0 obj\n7\nendobj\n";
        let dudosos = |flujo: &str| {
            let pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], flujo, NOTA, largo]);
            [pdf.replace("startxref", "startxxxx"), pdf].map(|pdf| {
                let cargado = cargar(pdf.as_bytes()).unwrap();
                let leido = contenido(&cargado.documento, 4);
                assert!(leido.starts_with("(uno)Tj"), "{flujo}: {leido}");
                cargado.dudosos.contains(&(4, 0))
            })
        };
        for dicho in [
            "/Length 7",
            "/L#65ngth 7",
            "/Length +7",
            "/Length 6 0 R",
            "/Length 7 /Name /Dos palabras",
        ] {
            let flujo = corto.replace("/Length 7", dicho);
            assert_eq!(dudosos(&flujo), [true; 2], "{flujo}");
        }
        for (antes, ahora) in [
            ("%oculto", ""),
            ("%oculto", " \r\n\t\n"),
            ("/Length 7", ""),
            ("/Length 7", "/Length 99 0 R"),
            ("/Length 7", "/Length 14"),
        ] {
            let flujo = corto.replace(antes, ahora);
            assert_eq!(dudosos(&flujo), [false; 2], "{flujo}");
        }
    }

    #[test]
    fn lo_que_el_indice_no_encuentra_se_busca_en_los_bytes() {
        let bueno = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO, NOTA]);
        let lugar = |objeto: &str| format!("{:010} 00000 n", bueno.find(objeto).unwrap());
        let otro = "0000000003 00000 n";
        let letra = CONTENIDO.replace("/Length 7", "/Length 7 /Name /Dos palabras");
        let casos = [
            bueno.replace(&lugar(CONTENIDO), otro),
            bueno.replace(&lugar(HOJA[2]), otro),
            bueno.replace(&lugar(HOJA[0]), otro),
            bueno.replace("startxref", "startxxxx"),
            bueno.replace("%PDF-1.4\n", ""),
            bueno
                .replace("\ntrailer", "\ntraiXXX")
                .replace("xref\n0 1", "xxxx\n0 1"),
            bueno.split("xref\n").next().unwrap().to_string(),
            escribir(&[HOJA[0], HOJA[1], HOJA[2], &letra, NOTA]),
            escribir(&[
                HOJA[0],
                HOJA[1],
                &HOJA[2].replace(" >>", ") >>"),
                CONTENIDO,
                NOTA,
            ]),
        ];
        for (caso, pdf) in casos.iter().enumerate() {
            let documento = documento(pdf.as_bytes());
            assert_eq!(documento.page_iter().count(), 1, "caso {caso}");
            assert_eq!(contenido(&documento, 4), "(uno)Tj", "caso {caso}");
            assert!(documento.objects.contains_key(&(3, 0)), "caso {caso}");
        }
    }

    #[test]
    fn gana_la_ultima_definicion_y_solo_cuentan_las_de_verdad() {
        let falsas = [
            "8 0 obj\n(en un texto 4 0 obj << >> endobj)\nendobj\n",
            "9 0 obj\n<< /Length 31 >>\nstream\n4 0 obj\n<< /Otro /PDF >>\nendobj\n\nendstream\nendobj\n",
        ];
        let viejo = CONTENIDO.replace("uno", "ant");
        let objetos = [
            HOJA[0], HOJA[1], HOJA[2], &viejo, CONTENIDO, falsas[0], falsas[1],
        ];
        let pdf = escribir(&objetos);
        let documento = documento(pdf.split("xref\n").next().unwrap().as_bytes());
        assert_eq!(contenido(&documento, 4), "(uno)Tj");
    }

    #[test]
    fn lo_que_vive_en_un_flujo_de_objetos_tambien_se_recupera() {
        let dentro = format!(
            "1 0 2 34 {}{}",
            "<< /Type /Catalog /Pages 2 0 R >> ", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>"
        );
        let flujo = format!(
            "7 0 obj\n<< /Type /ObjStm /N 2 /First 9 /Length {} >>\nstream\n{dentro}\nendstream\nendobj\n",
            dentro.len()
        );
        let sin_largo = flujo.replace("/Length", "/Largo");
        for flujo in [flujo, sin_largo] {
            let pdf = escribir(&[HOJA[2], CONTENIDO, &flujo]);
            let documento = documento(pdf.split("xref\n").next().unwrap().as_bytes());
            assert_eq!(documento.page_iter().count(), 1);
            assert_eq!(contenido(&documento, 4), "(uno)Tj");
        }
    }

    #[test]
    fn lo_borrado_no_revive_al_rehacer_el_indice() {
        let antes = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO, NOTA]);
        let borrada = agregar(&antes, &[], &[5], "");
        let intacta = documento(borrada.as_bytes());
        assert!(!intacta.objects.contains_key(&(5, 0)));

        let lugar = format!("{:010} 00000 n", antes.find(CONTENIDO).unwrap());
        let rota = borrada.replace(&lugar, "0000000003 00000 n");
        assert_ne!(rota, borrada);
        let casos = [
            rota,
            borrada.replace("startxref", "startxxxx"),
            borrada.replace("startxref\n", "startxref\n9"),
            borrada.replace("%PDF-1.4\n", ""),
            borrada.replace("%PDF-1.4\n", "") + "%PDF-1.4\n",
        ];
        for (caso, rota) in casos.iter().enumerate() {
            let documento = documento(rota.as_bytes());
            assert_eq!(contenido(&documento, 4), "(uno)Tj", "caso {caso}");
            assert!(!documento.objects.contains_key(&(5, 0)), "caso {caso}");
        }
        let vuelta = agregar(&borrada, &[NOTA], &[], "").replace("startxref", "startxxxx");
        let hasta = vuelta.rfind("xref\n0 1").unwrap();
        let documento = documento(&vuelta.as_bytes()[..hasta]);
        assert!(documento.objects.contains_key(&(5, 0)));
    }

    #[test]
    fn lo_borrado_en_un_indice_comprimido_tampoco_revive() {
        let mut pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO, NOTA]);
        let lugar = pdf.len();
        let objetos = [HOJA[0], HOJA[1], HOJA[2], CONTENIDO];
        let lugares = objetos.map(|objeto| format!("01{:04x}00", pdf.find(objeto).unwrap()));
        let entradas = format!("00000000{}00000001 01{lugar:04x}00>", lugares.concat());
        pdf += &format!(
            "6 0 obj\n<< /Type /XRef /Size 7 /W [1 2 1] /Root 1 0 R /Filter /ASCIIHexDecode /Length {} >>\nstream\n{entradas}\nendstream\nendobj\nstartxref\n{lugar}\n%%EOF\n",
            entradas.len()
        );
        for pdf in [pdf.clone(), pdf.replace("startxref", "startxxxx")] {
            let documento = documento(pdf.as_bytes());
            assert_eq!(contenido(&documento, 4), "(uno)Tj");
            assert!(!documento.objects.contains_key(&(5, 0)), "{pdf}");
        }
    }

    #[test]
    fn si_no_tiene_arreglo_el_error_es_el_de_la_primera_carga() {
        let casos = [
            (
                "no es un pdf 1 0 obj << /Type /Catalog >> endobj",
                NO_ES_PDF,
            ),
            (&escribir(&["1 0 obj\n<<\nendobj\n"]), SIN_PAGINAS),
        ];
        for (basura, error) in casos {
            assert_eq!(abrir(basura.as_bytes()).err(), Some(error), "{basura}");
        }
    }

    #[test]
    fn el_cifrado_que_lopdf_no_entiende_se_rechaza() {
        let al_abrir = |cambiar: &dyn Fn(&mut Document, ObjectId)| {
            let mut documento = cifrado("");
            let cifrado = documento.trailer.get(b"Encrypt").unwrap();
            let cifrado = cifrado.as_reference().unwrap();
            cambiar(&mut documento, cifrado);
            abrir(&bytes(&mut documento)).err()
        };
        assert_eq!(al_abrir(&|_, _| {}), None);
        let filtros = al_abrir(&|documento, cifrado| {
            let filtros = documento.add_object(Dictionary::new());
            let cifrado = documento.get_dictionary_mut(cifrado).unwrap();
            cifrado.set("CF", filtros);
        });
        assert_eq!(filtros, Some(CON_CONTRASENA));
        let uno = al_abrir(&|documento, cifrado| {
            let filtro = documento.add_object(Dictionary::new());
            let cifrado = documento.get_dictionary_mut(cifrado).unwrap();
            cifrado.set("CF", dictionary! { "StdCF" => filtro });
        });
        assert_eq!(uno, Some(CON_CONTRASENA));
        let suyo = al_abrir(&|documento, _| {
            let mut flujos = documento.objects.values_mut();
            let flujo = flujos.find_map(|objeto| objeto.as_stream_mut().ok());
            flujo.unwrap().dict.set("Filter", vec!["Crypt".into()]);
        });
        assert_eq!(suyo, Some(CON_CONTRASENA));
    }

    #[test]
    fn un_cifrado_que_abre_sin_contrasena_tambien_se_rehace() {
        let bueno = bytes(&mut cifrado(""));
        let esperado = documento(&bueno);
        let contenidos = |documento: &Document| -> Vec<Vec<u8>> {
            let flujos = documento.objects.values();
            let flujos = flujos.filter_map(|objeto| objeto.as_stream().ok());
            flujos.map(|flujo| flujo.content.clone()).collect()
        };
        assert!(!contenidos(&esperado).is_empty());
        assert!(faltan(&esperado).is_empty());
        // Una línea de más corre todas las posiciones del índice.
        let renglon = bueno.iter().position(|&byte| byte == b'\n').unwrap() + 1;
        let (cabeza, cuerpo) = bueno.split_at(renglon);
        let corrido = [cabeza, b"% una linea de mas\n", cuerpo].concat();
        let rehecho = documento(&corrido);
        assert_eq!(contenidos(&rehecho), contenidos(&esperado));
        // Sin nada que diga que está cifrado, abrirlo daría basura.
        let indice = buscar(&bueno, b"/Encrypt").unwrap();
        assert_eq!(cargar(&bueno[..indice]).err(), Some(NO_ES_PDF));
    }

    #[test]
    fn una_cita_a_lo_que_no_esta_en_ningun_lado_no_estorba() {
        let pdf = escribir(&[HOJA[0], HOJA[1], HOJA[2], CONTENIDO]);
        let documento = documento(pdf.as_bytes());
        assert_eq!(documento.page_iter().count(), 1);
        assert_eq!(faltan(&documento), BTreeSet::from([(5, 0)]));
    }
}
