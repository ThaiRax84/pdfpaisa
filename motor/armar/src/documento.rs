use crate::campos;
use crate::carga::cargar;
use crate::errores::{DEMASIADO_GRANDE, Resultado, SIN_ESA_PAGINA, SIN_PAGINAS};
use crate::herencia::heredar;
use crate::lectura::{completo, diccionario, nombre, resolver};
use crate::limpieza::Antes;
use crate::tabla::{Escogido, NUNCA_ES, Papel, Tabla};
use crate::visores::{Habia, Nombrados, nombrados};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::iter;
use std::rc::Rc;

// El mismo tope de profundidad con el que lopdf recorre el árbol de páginas.
const NIVELES_DEL_ARBOL: usize = 256;
const ESCAPES_DE_UNA_CADENA: usize = 32;

type Destinos = HashMap<Vec<u8>, Object>;

pub struct Fuente {
    documento: Document,
    paginas: Vec<ObjectId>,
    /// Se juntan una vez: un archivo puede dividirse en miles de salidas.
    apartables: HashSet<ObjectId>,
    /// Lo que otro lector quizá lee distinto.
    dudosos: HashSet<ObjectId>,
    /// Las hojas que otro visor puede ver distintas, porque heredan otra cosa por su `/Parent`.
    dudosas: HashSet<ObjectId>,
}

pub struct Eleccion {
    pub archivo: usize,
    pub pagina: usize,
    pub giro: i64,
}

pub struct Armado {
    pub documento: Document,
    pub paginas: Vec<ObjectId>,
    pub faltan_hojas: bool,
    /// Si otro visor podía ver distinta una de las hojas elegidas.
    pub hojas_dudosas: bool,
    /// El número al que apunta lo que llevaba a una hoja que no sale.
    pub fuera: ObjectId,
    pub antes: Antes,
    /// Lo copiado que otro lector quizá lee distinto.
    pub dudosos: HashSet<ObjectId>,
}

impl Fuente {
    pub fn abrir(bytes: &[u8], hojas: Vec<ObjectId>) -> Resultado<Self> {
        let cargado = cargar(bytes)?;
        let mut fuente = Self::con_perdidos(cargado.documento, hojas, &cargado.perdidos)?;
        fuente.dudosos = cargado.dudosos;
        if cargado.otro_catalogo {
            fuente.dudosas.extend(&fuente.paginas);
        }
        Ok(fuente)
    }

    pub fn de_documento(documento: Document, paginas: Vec<ObjectId>) -> Resultado<Self> {
        Self::con_perdidos(documento, paginas, &HashSet::new())
    }

    /// Sus hojas son las de la lista, que hace el que dibuja: aquí no se escoge ninguna.
    fn con_perdidos(
        mut documento: Document,
        paginas: Vec<ObjectId>,
        perdidos: &HashSet<ObjectId>,
    ) -> Resultado<Self> {
        if paginas.is_empty() {
            return Err(SIN_PAGINAS);
        }
        let dudosas = heredar(&mut documento, &paginas, perdidos)?;
        hacer_directos_los_destinos(&mut documento);
        let anotaciones = anotaciones_de(&documento, &paginas);
        // Lo que está en la lista y no es un diccionario puede ser el contenido de otra hoja.
        let hojas = paginas.iter().copied();
        let hojas = hojas.filter(|&hoja| documento.get_dictionary(hoja).is_ok());
        let apartables = anotaciones.into_iter().chain(hojas).collect();
        Ok(Self {
            documento,
            paginas,
            apartables,
            dudosos: HashSet::new(),
            dudosas,
        })
    }

    pub fn total(&self) -> usize {
        self.paginas.len()
    }

    /// Si esa hoja está en la lista y en el archivo: en su lugar nunca sale otra ni una en blanco.
    fn trae(&self, pagina: usize) -> bool {
        let lugar = pagina.checked_sub(1);
        let id = lugar.and_then(|lugar| self.paginas.get(lugar));
        id.is_some_and(|&id| es_hoja(&self.documento, id))
    }

    pub fn se_podia_llenar(&self, pagina: usize) -> bool {
        pagina
            .checked_sub(1)
            .and_then(|lugar| {
                self.documento
                    .get_dictionary(*self.paginas.get(lugar)?)
                    .ok()
            })
            .is_some_and(|hoja| campos::se_podia_llenar(&self.documento, hoja))
    }

    fn pide_redibujar(&self) -> bool {
        let documento = &self.documento;
        let pide = documento
            .catalog()
            .and_then(|catalogo| documento.get_dict_in_dict(catalogo, b"AcroForm"))
            .and_then(|formulario| documento.dereference(formulario.get(b"NeedAppearances")?));
        matches!(pide, Ok((_, Object::Boolean(true))))
    }
}

fn es_hoja(documento: &Document, id: ObjectId) -> bool {
    documento.get_dictionary(id).is_ok_and(|hoja| {
        let tipo = nombre(documento, hoja, b"Type");
        !hoja.has(b"Kids") && !matches!(tipo, Some(b"Pages" | b"Catalog"))
    })
}

fn hacer_directos_los_destinos(documento: &mut Document) {
    let destinos = destinos_con_nombre(documento);
    // El nombre de una liga también puede venir en un objeto aparte.
    let apartes: HashMap<ObjectId, Vec<u8>> = documento
        .objects
        .iter()
        .filter_map(|(&id, objeto)| Some((id, bytes_del_nombre(objeto)?.to_vec())))
        .collect();
    documento.traverse_objects(|objeto| {
        if let Object::Dictionary(diccionario) = objeto {
            hacer_directo(diccionario, &destinos, &apartes);
        }
    });
}

fn hacer_directo(
    diccionario: &mut Dictionary,
    destinos: &Destinos,
    apartes: &HashMap<ObjectId, Vec<u8>>,
) {
    let clave: &[u8] = if vale(diccionario, b"Subtype", b"Link") {
        b"Dest"
    } else if vale(diccionario, b"S", b"GoTo") {
        b"D"
    } else {
        return;
    };
    let Ok(valor) = diccionario.get(clave) else {
        return;
    };
    let aparte = || apartes.get(&valor.as_reference().ok()?).map(Vec::as_slice);
    let Some(nombre) = bytes_del_nombre(valor).or_else(aparte) else {
        return;
    };
    let directo = destinos.get(nombre).cloned();
    match directo {
        Some(destino) => diccionario.set(clave, destino),
        None => {
            diccionario.remove(clave);
        }
    }
}

fn vale(diccionario: &Dictionary, clave: &[u8], nombre: &[u8]) -> bool {
    diccionario.get(clave).and_then(Object::as_name).ok() == Some(nombre)
}

fn bytes_del_nombre(objeto: &Object) -> Option<&[u8]> {
    match objeto {
        Object::Name(bytes) | Object::String(bytes, _) => Some(bytes),
        _ => None,
    }
}

fn destinos_con_nombre(documento: &Document) -> Destinos {
    let mut destinos = Destinos::new();
    let Ok(catalogo) = documento.catalog() else {
        return destinos;
    };
    if let Ok(nombres) = documento.get_dict_in_dict(catalogo, b"Names")
        && let Ok(arbol) = nombres.get(b"Dests")
    {
        leer_arbol(documento, arbol, &mut destinos);
    }
    if let Ok(antiguos) = documento.get_dict_in_dict(catalogo, b"Dests") {
        for (nombre, valor) in antiguos.iter() {
            anotar_destino(documento, &mut destinos, nombre, valor);
        }
    }
    destinos
}

fn leer_arbol(documento: &Document, raiz: &Object, destinos: &mut Destinos) {
    let mut vistos = HashSet::new();
    let mut pila = vec![raiz];
    while let Some(objeto) = pila.pop() {
        match objeto {
            Object::Reference(id) if vistos.insert(*id) => pila.extend(documento.objects.get(id)),
            Object::Array(hijos) => pila.extend(hijos),
            Object::Dictionary(nodo) => {
                pila.extend(nodo.get(b"Kids").ok());
                if let Ok(pares) = nodo.get(b"Names")
                    && pares.as_reference().map_or(true, |id| vistos.insert(id))
                {
                    anotar_pares(documento, pares, destinos);
                }
            }
            _ => {}
        }
    }
}

fn anotar_pares(documento: &Document, pares: &Object, destinos: &mut Destinos) {
    let Ok((_, Object::Array(pares))) = documento.dereference(pares) else {
        return;
    };
    for [nombre, valor] in pares.as_chunks().0 {
        if let Some(nombre) = bytes_del_nombre(nombre) {
            anotar_destino(documento, destinos, nombre, valor);
        }
    }
}

fn anotar_destino(documento: &Document, destinos: &mut Destinos, nombre: &[u8], valor: &Object) {
    if let Some(destino) = destino_directo(documento, valor) {
        destinos.entry(nombre.to_vec()).or_insert(destino);
    }
}

// Solo la página, el modo y sus números: lo demás que traiga la lista no se repite en cada liga.
fn destino_directo(documento: &Document, valor: &Object) -> Option<Object> {
    let (_, mut valor) = documento.dereference(valor).ok()?;
    if let Ok(diccionario) = valor.as_dict() {
        valor = documento.dereference(diccionario.get(b"D").ok()?).ok()?.1;
    }
    let lista = valor.as_array().ok()?;
    let pagina = lista.first()?.as_reference().ok()?;
    let vista = lista.iter().skip(1).take(5).map(|x| match x {
        Object::Name(modo) if modo.len() <= 8 => x.clone(),
        Object::Integer(_) | Object::Real(_) => x.clone(),
        _ => Object::Null,
    });
    Some(Object::Array(
        iter::once(Object::Reference(pagina)).chain(vista).collect(),
    ))
}

/// Suelta los archivos que ya no hacen falta en otra salida: sus contenidos se mueven sin copiarse.
pub fn armar(
    fuentes: &mut [Option<Fuente>],
    elegidas: &[Eleccion],
    sigue: impl Fn(usize) -> bool,
) -> Resultado<Armado> {
    validar(fuentes, elegidas)?;
    let mut documento = Document::with_version("1.7");
    let raiz = documento.new_object_id();
    // Uno apunta a una página que no sale y el otro a lo que ya no estaba en su archivo.
    let fuera = documento.new_object_id();
    let ausente = documento.new_object_id();
    let paginas: Vec<ObjectId> = elegidas.iter().map(|_| documento.new_object_id()).collect();
    let mut capas = Capas::default();
    let mut faltan_hojas = false;
    let mut antes = Antes::default();
    let mut dudosos = HashSet::new();
    let mut hojas_dudosas = false;
    for (archivo, lugar) in fuentes.iter_mut().enumerate() {
        let Some(fuente) = lugar else {
            continue;
        };
        let suyas: Vec<Hoja> = elegidas
            .iter()
            .zip(&paginas)
            .filter(|(eleccion, _)| eleccion.archivo == archivo)
            .map(|(eleccion, &nueva)| Hoja {
                origen: fuente.paginas[eleccion.pagina - 1],
                nueva,
                giro: eleccion.giro,
            })
            .collect();
        if !suyas.is_empty() {
            if fuente.pide_redibujar() {
                antes
                    .por_redibujar
                    .extend(suyas.iter().map(|hoja| hoja.nueva));
            }
            let mut origenes = suyas.iter().map(|hoja| hoja.origen);
            hojas_dudosas |= origenes.any(|hoja| fuente.dudosas.contains(&hoja));
            let copia = Copia::nueva(fuente, &mut documento, [fuera, ausente], &suyas);
            faltan_hojas |= copia.faltan_hojas();
            let flujos = copia.copiar(&suyas, raiz, &mut capas, &mut antes.recursos, &mut dudosos);
            llevar_contenidos(fuente, &mut documento, flujos, sigue(archivo));
        }
        if !sigue(archivo) {
            *lugar = None;
        }
    }
    cerrar(&mut documento, raiz, &paginas, capas);
    Ok(Armado {
        documento,
        paginas,
        faltan_hojas,
        hojas_dudosas,
        fuera,
        antes,
        dudosos,
    })
}

/// El contenido de cada flujo que lista `copiar` cambia de dueño con la última de sus copias.
fn llevar_contenidos(
    fuente: &mut Fuente,
    destino: &mut Document,
    flujos: Vec<(ObjectId, ObjectId)>,
    sigue: bool,
) {
    let mut faltan: HashMap<ObjectId, usize> = HashMap::new();
    for (origen, _) in &flujos {
        *faltan.entry(*origen).or_default() += 1;
    }
    for (origen, nuevo) in flujos {
        let faltan = faltan.entry(origen).or_default();
        *faltan -= 1;
        if let Some(Object::Stream(suyo)) = fuente.documento.objects.get_mut(&origen)
            && let Some(Object::Stream(copia)) = destino.objects.get_mut(&nuevo)
        {
            copia.set_content(if sigue || *faltan > 0 {
                suyo.content.clone()
            } else {
                std::mem::take(&mut suyo.content)
            });
        }
    }
}

fn validar(fuentes: &[Option<Fuente>], elegidas: &[Eleccion]) -> Resultado<()> {
    if elegidas.is_empty() {
        return Err(SIN_PAGINAS);
    }
    let existe = |eleccion: &Eleccion| {
        fuentes
            .get(eleccion.archivo)
            .and_then(Option::as_ref)
            .is_some_and(|fuente| fuente.trae(eleccion.pagina))
            && matches!(eleccion.giro, 0 | 90 | 180 | 270)
    };
    if elegidas.iter().all(existe) {
        Ok(())
    } else {
        Err(SIN_ESA_PAGINA)
    }
}

fn cerrar(documento: &mut Document, raiz: ObjectId, paginas: &[ObjectId], capas: Capas) {
    let hijos: Vec<Object> = paginas.iter().map(|&id| id.into()).collect();
    let arbol = dictionary! { "Type" => "Pages", "Count" => paginas.len() as i64, "Kids" => hijos };
    documento.objects.insert(raiz, arbol.into());
    let mut catalogo = dictionary! { "Type" => "Catalog", "Pages" => raiz };
    if !capas.todas.is_empty() {
        let vista = dictionary! { "ON" => capas.encendidas, "OFF" => capas.apagadas };
        catalogo.set(
            "OCProperties",
            dictionary! { "OCGs" => capas.todas, "D" => vista },
        );
    }
    let catalogo = documento.add_object(catalogo);
    documento.trailer.set("Root", catalogo);
}

#[derive(Default)]
struct Capas {
    todas: Vec<Object>,
    encendidas: Vec<Object>,
    apagadas: Vec<Object>,
}

struct Hoja {
    origen: ObjectId,
    nueva: ObjectId,
    giro: i64,
}

// Lo que se lleva de un archivo: cada objeto suyo se copia una sola vez en cada papel.
struct Copia<'a> {
    fuente: &'a Fuente,
    origen: &'a Document,
    tabla: Tabla<'a>,
    destino: &'a mut Document,
    nuevos: HashMap<(ObjectId, Papel), ObjectId>,
    // Anotaciones de la página repetida que se está copiando: mandan sobre `nuevos`.
    propios: HashMap<ObjectId, ObjectId>,
    pendientes: Vec<(ObjectId, Papel, ObjectId)>,
    // Los que ya se leyeron, porque muchas hojas pueden compartirlos.
    leidos: HashMap<(ObjectId, Papel), Rc<Nombrados>>,
    // Los recursos que tenía cada dueño ya copiado.
    habia: Vec<(ObjectId, Vec<Rc<Nombrados>>)>,
    // Las anotaciones de las hojas elegidas; las demás del archivo no salen.
    salen: HashSet<ObjectId>,
    fuera: ObjectId,
    ausente: ObjectId,
    // Si a lo que se está copiando se le quitó algo que otro visor podría entender.
    con_algo_ajeno: bool,
    // Los recursos escritos dentro de otro objeto a los que se les quitó algo así.
    recursos_dudosos: Vec<ObjectId>,
}

impl<'a> Copia<'a> {
    fn nueva(
        fuente: &'a Fuente,
        destino: &'a mut Document,
        [fuera, ausente]: [ObjectId; 2],
        hojas: &[Hoja],
    ) -> Self {
        let mut nuevos = HashMap::new();
        for hoja in hojas {
            nuevos
                .entry((hoja.origen, Papel::Hoja))
                .or_insert(hoja.nueva);
        }
        let elegidas: Vec<ObjectId> = nuevos.keys().map(|&(id, _)| id).collect();
        Self {
            fuente,
            origen: &fuente.documento,
            tabla: Tabla::de(&fuente.documento),
            destino,
            nuevos,
            propios: HashMap::new(),
            pendientes: Vec::new(),
            leidos: HashMap::new(),
            habia: Vec::new(),
            salen: anotaciones_de(&fuente.documento, &elegidas)
                .into_iter()
                .collect(),
            fuera,
            ausente,
            con_algo_ajeno: false,
            recursos_dudosos: Vec::new(),
        }
    }

    // Antes de copiar, `nuevos` tiene solo las hojas elegidas.
    fn faltan_hojas(&self) -> bool {
        let mut paginas = self.fuente.paginas.iter();
        paginas.any(|&pagina| !self.nuevos.contains_key(&(pagina, Papel::Hoja)))
    }

    /// Devuelve los flujos que dejó sin contenido, con su número de antes y el nuevo.
    fn copiar(
        mut self,
        hojas: &[Hoja],
        raiz: ObjectId,
        capas: &mut Capas,
        habia: &mut Habia,
        dudosos: &mut HashSet<ObjectId>,
    ) -> Vec<(ObjectId, ObjectId)> {
        let es_dudoso = |origen| self.fuente.dudosos.contains(&origen);
        let suyas = hojas.iter().filter(|hoja| es_dudoso(hoja.origen));
        dudosos.extend(suyas.map(|hoja| hoja.nueva));
        for hoja in hojas {
            self.copiar_pagina(hoja, raiz, dudosos);
        }
        self.copiar_capas(capas);
        let mut flujos = Vec::new();
        while let Some((origen, papel, nuevo)) = self.pendientes.pop() {
            let Some(objeto) = self.origen.objects.get(&origen) else {
                continue;
            };
            dudosos.extend(es_dudoso(origen).then_some(nuevo));
            let copia = match objeto {
                Object::Stream(flujo) if !solo_sus_claves(papel) => {
                    if !self.tabla.no_usa_su_cuerpo(papel, &flujo.dict) {
                        flujos.push((origen, nuevo));
                    }
                    if matches!(papel, Papel::Forma | Papel::Trama) {
                        self.anotar_recursos(&flujo.dict, nuevo);
                    }
                    // Los que trae el contenido de una hoja solo los usa Firefox.
                    let suyos = flujo.dict.get(b"Resources").ok();
                    let suyos = suyos.map(|suyos| resolver(self.origen, suyos));
                    self.con_algo_ajeno |= papel == Papel::Contenido
                        && suyos.and_then(diccionario).is_some_and(|de| !de.is_empty());
                    self.flujo(papel, flujo, Vec::new())
                }
                objeto => {
                    if let Object::Dictionary(letra) = objeto
                        && papel == Papel::Letra
                        && self.es_type3(letra)
                    {
                        self.anotar_recursos(letra, nuevo);
                    }
                    self.copia_de(papel, objeto)
                }
            };
            self.poner(nuevo, copia, dudosos);
        }
        habia.extend(self.habia);
        dudosos.extend(self.recursos_dudosos);
        flujos
    }

    fn poner(&mut self, nuevo: ObjectId, copia: Object, dudosos: &mut HashSet<ObjectId>) {
        dudosos.extend(std::mem::take(&mut self.con_algo_ajeno).then_some(nuevo));
        self.destino.objects.insert(nuevo, copia);
    }

    fn copiar_pagina(&mut self, hoja: &Hoja, raiz: ObjectId, dudosos: &mut HashSet<ObjectId>) {
        let mut pagina = self
            .origen
            .get_dictionary(hoja.origen)
            .cloned()
            .unwrap_or_default();
        self.anotar_los_de_la_hoja(&pagina, hoja.nueva);
        pagina.remove(b"Parent");
        let rotacion = grados(self.origen, pagina.remove(b"Rotate"));
        let primera = self.nuevos.get(&(hoja.origen, Papel::Hoja));
        let repetida = primera != Some(&hoja.nueva);
        let anotaciones = repetida.then(|| pagina.remove(b"Annots")).flatten();
        let anotaciones =
            anotaciones.map(|lista| self.anotaciones_propias(&lista, hoja.nueva, dudosos));
        let mut pagina = self.diccionario(Papel::Hoja, &pagina);
        if let Some(lista) = anotaciones {
            pagina.set("Annots", lista);
        }
        pagina.set("Type", "Page");
        pagina.set("Parent", raiz);
        pagina.set("Rotate", (rotacion + hoja.giro) % 360);
        self.poner(hoja.nueva, pagina.into(), dudosos);
    }

    // Una página repetida lleva anotaciones suyas: se puede tocar las de una sin tocar la otra.
    fn anotaciones_propias(
        &mut self,
        lista: &Object,
        pagina: ObjectId,
        dudosos: &mut HashSet<ObjectId>,
    ) -> Object {
        let elementos = match self.origen.dereference(lista) {
            Ok((_, Object::Array(elementos))) => elementos.as_slice(),
            _ => &[],
        };
        for id in elementos.iter().filter_map(|x| x.as_reference().ok()) {
            if self.se_copia(id) {
                self.propios
                    .entry(id)
                    .or_insert_with(|| self.destino.new_object_id());
            }
        }
        let mut propios: Vec<(ObjectId, ObjectId)> =
            self.propios.iter().map(|(&a, &b)| (a, b)).collect();
        // El orden de un `HashMap` cambia con la memoria, y con él los números de los objetos.
        propios.sort_unstable();
        for (origen, nuevo) in propios {
            let papel = self.tabla.escoger(&[Papel::Anotacion], &origen.into());
            if let (Escogido::Papel(papel), Some(anotacion)) =
                (papel, self.origen.objects.get(&origen))
            {
                let mut anotacion = self.copia_de(papel, anotacion);
                cambiar_de_pagina(&mut anotacion, pagina);
                self.poner(nuevo, anotacion, dudosos);
            }
        }
        let mut copias: Vec<Object> = elementos
            .iter()
            .filter_map(|x| self.parte(&[Papel::Anotacion], x))
            .collect();
        for copia in &mut copias {
            cambiar_de_pagina(copia, pagina);
        }
        self.propios.clear();
        Object::Array(copias)
    }

    fn se_copia(&self, id: ObjectId) -> bool {
        let apartada = self.fuente.apartables.contains(&id) && !self.salen.contains(&id);
        !apartada
            && self
                .origen
                .objects
                .get(&id)
                .is_some_and(|objeto| !es_del_arbol(objeto))
    }

    fn referencia(&mut self, origen: ObjectId, papel: Papel) -> ObjectId {
        let propio = self
            .propios
            .get(&origen)
            .filter(|_| matches!(papel, Papel::Nota | Papel::Campo));
        if let Some(&nuevo) = propio.or_else(|| self.nuevos.get(&(origen, papel))) {
            return nuevo;
        }
        let existe = self.origen.objects.contains_key(&origen);
        // De unos recursos no sale nada más que sus categorías: pueden ser los de cualquiera.
        let se_copia = papel == Papel::Recursos || self.se_copia(origen);
        // Las hojas que salen ya están en `nuevos`.
        let nuevo = if existe && papel != Papel::Hoja && se_copia {
            let nuevo = self.destino.new_object_id();
            self.pendientes.push((origen, papel, nuevo));
            nuevo
        } else if existe {
            self.fuera
        } else {
            self.ausente
        };
        self.nuevos.insert((origen, papel), nuevo);
        nuevo
    }

    fn anotar_recursos(&mut self, dueno: &Dictionary, nuevo: ObjectId) {
        let suyos = self.nombrados(dueno, None);
        self.habia.extend(suyos.map(|suyos| (nuevo, vec![suyos])));
    }

    fn anotar_los_de_la_hoja(&mut self, hoja: &Dictionary, nueva: ObjectId) {
        let mut todos = vec![self.nombrados(hoja, None).unwrap_or_default()];
        let mut nodo = hoja;
        for _ in 0..NIVELES_DEL_ARBOL {
            let Some((id, padre)) = self.padre(nodo) else {
                break;
            };
            // Lo que heredó ya está: es el mismo objeto.
            let suyos = self.nombrados(padre, Some(id));
            todos.extend(suyos.filter(|suyos| !todos.iter().any(|unos| Rc::ptr_eq(unos, suyos))));
            nodo = padre;
        }
        self.habia.push((nueva, todos));
    }

    fn padre(&self, nodo: &Dictionary) -> Option<(ObjectId, &'a Dictionary)> {
        let id = nodo.get(b"Parent").and_then(Object::as_reference).ok()?;
        Some((id, self.origen.get_dictionary(id).ok()?))
    }

    /// Se leen una vez si vienen en un objeto aparte.
    fn nombrados(&mut self, dueno: &Dictionary, id: Option<ObjectId>) -> Option<Rc<Nombrados>> {
        let recursos = dueno.get(b"Resources").ok()?;
        let aparte = recursos.as_reference().ok();
        let cual = aparte.map(|id| (id, Papel::Recursos));
        let leer = || Rc::new(nombrados(self.origen, dueno));
        Some(match cual.or(id.map(|id| (id, Papel::Arbol))) {
            Some(cual) => self.leidos.entry(cual).or_insert_with(leer).clone(),
            None => leer(),
        })
    }

    fn es_type3(&self, letra: &Dictionary) -> bool {
        nombre(self.origen, letra, b"Subtype") == Some(b"Type3")
    }

    /// `None` si no sale: el lugar no lo acepta.
    fn valor(&mut self, papeles: &'static [Papel], valor: &Object) -> Option<Object> {
        let papel = match self.tabla.escoger(papeles, valor) {
            Escogido::Papel(papel) => papel,
            Escogido::Nada => papeles[0],
            Escogido::Fuera => return None,
            Escogido::Ajeno => {
                self.con_algo_ajeno = true;
                return None;
            }
        };
        // Aparte, porque a una letra Type3 se le quitan los glifos que nadie escribe.
        if let Object::Dictionary(letra) = valor
            && papel == Papel::Letra
            && self.es_type3(letra)
        {
            let copia = self.diccionario(papel, letra);
            let nueva = self.destino.add_object(copia);
            self.anotar_recursos(letra, nueva);
            return Some(nueva.into());
        }
        Some(self.copia_de(papel, valor))
    }

    /// Lo que no acepta una lista deja su lugar vacío, para que lo demás no se recorra.
    fn parte(&mut self, papeles: &'static [Papel], valor: &Object) -> Option<Object> {
        match self.tabla.escoger(papeles, valor) {
            Escogido::Fuera => None,
            _ => Some(self.valor(papeles, valor).unwrap_or(Object::Null)),
        }
    }

    // El lector ya limita la profundidad de lo escrito; las referencias esperan en `pendientes`.
    fn copia_de(&mut self, papel: Papel, objeto: &Object) -> Object {
        match objeto {
            Object::Reference(id) => self.referencia(*id, papel).into(),
            Object::Array(partes) => {
                let copias = partes.iter().enumerate().filter_map(|(cual, parte)| {
                    let papeles = self.tabla.acepta_en_lista(papel, partes, cual)?;
                    self.parte(papeles, parte)
                });
                Object::Array(copias.collect())
            }
            Object::Stream(flujo) if !solo_sus_claves(papel) => {
                self.flujo(papel, flujo, flujo.content.clone())
            }
            Object::String(bytes, formato) => cadena(bytes, *formato),
            objeto => match diccionario(objeto) {
                Some(de) => self.diccionario(papel, de).into(),
                None => objeto.clone(),
            },
        }
    }

    fn flujo(&mut self, papel: Papel, flujo: &Stream, contenido: Vec<u8>) -> Object {
        let mut propiedades = Dictionary::new();
        let vacio = self.tabla.no_usa_su_cuerpo(papel, &flujo.dict);
        let del_cuerpo: [&[u8]; 3] = [b"Length", b"Filter", b"DecodeParms"];
        for (clave, valor) in &flujo.dict {
            // El largo lo escribe el que guarda.
            let sobra = clave == b"Length" || (vacio && del_cuerpo.contains(&clave.as_slice()));
            if !sobra
                && let Some(papeles) = self.tabla.acepta_en_flujo(papel, &flujo.dict, clave)
                && self.dice_lo_que_es(papel, clave, valor)
                && let Some(copia) = self.valor(papeles, valor)
            {
                propiedades.set(clave.clone(), copia);
            }
        }
        let contenido = if vacio { Vec::new() } else { contenido };
        Object::Stream(Stream::new(propiedades, contenido))
    }

    fn diccionario(&mut self, papel: Papel, origen: &Dictionary) -> Dictionary {
        let mut copia = Dictionary::new();
        for (clave, valor) in origen {
            let Some(papeles) = self.tabla.acepta(papel, origen, clave) else {
                continue;
            };
            if !self.dice_lo_que_es(papel, clave, valor) {
                continue;
            }
            let valor = if let Papel::Categoria(_) = papel {
                self.recurso(papeles, valor)
            } else {
                self.valor(papeles, valor)
            };
            if let Some(valor) = valor {
                copia.set(clave.clone(), valor);
            }
        }
        if papel == Papel::Nota {
            self.con_algo_ajeno |= pierde_su_texto(self.origen, origen);
        }
        copia
    }

    /// Un campo sí dice serlo: se pinta en la hoja y no sale.
    fn dice_lo_que_es(&mut self, papel: Papel, clave: &[u8], valor: &Object) -> bool {
        let dicho = (clave, resolver(self.origen, valor).as_name().unwrap_or(b""));
        let es_otra_cosa = papel != Papel::Campo && NUNCA_ES.contains(&dicho);
        self.con_algo_ajeno |= es_otra_cosa;
        !es_otra_cosa
    }

    /// Si se le quitó algo va aparte, para que solo haya dudas donde se use. Del que no sale no se dice
    /// nada: si alguien lo usa, se nota al recortar.
    fn recurso(&mut self, papeles: &'static [Papel], valor: &Object) -> Option<Object> {
        let ya_habia = std::mem::take(&mut self.con_algo_ajeno);
        let copia = self.valor(papeles, valor);
        let dudoso = std::mem::replace(&mut self.con_algo_ajeno, ya_habia);
        let copia = copia?;
        if !dudoso {
            return Some(copia);
        }
        let aparte = match copia {
            Object::Reference(id) => id,
            copia => self.destino.add_object(copia),
        };
        self.recursos_dudosos.push(aparte);
        Some(aparte.into())
    }

    fn copiar_capas(&mut self, capas: &mut Capas) {
        let origen = self.origen;
        let Ok(propiedades) = origen
            .catalog()
            .and_then(|catalogo| origen.get_dict_in_dict(catalogo, b"OCProperties"))
        else {
            return;
        };
        let vista = origen.get_dict_in_dict(propiedades, b"D").ok();
        let todas = referencias_en(origen, Some(propiedades), b"OCGs");
        let encendidas = referencias_en(origen, vista, b"ON");
        let mut apagadas = referencias_en(origen, vista, b"OFF");
        // Con `BaseState OFF` nace apagado lo que no está en `ON`, y el catálogo nuevo no lo dice.
        if vista.is_some_and(|vista| nombre(origen, vista, b"BaseState") == Some(b"OFF")) {
            let listadas: HashSet<ObjectId> = encendidas.iter().chain(&apagadas).copied().collect();
            apagadas.extend(todas.iter().filter(|id| !listadas.contains(id)));
        }
        capas.todas.extend(self.referencias(&todas));
        capas.encendidas.extend(self.referencias(&encendidas));
        capas.apagadas.extend(self.referencias(&apagadas));
    }

    fn referencias(&mut self, origenes: &[ObjectId]) -> Vec<Object> {
        let sin_nada = [self.fuera, self.ausente];
        origenes
            .iter()
            .map(|&id| self.referencia(id, Papel::Capa))
            .filter(|id| !sin_nada.contains(id))
            .map(Object::Reference)
            .collect()
    }
}

/// Aunque venga como flujo, de esto solo salen sus claves.
fn solo_sus_claves(papel: Papel) -> bool {
    matches!(
        papel,
        Papel::Recursos | Papel::Categoria(_) | Papel::Marca | Papel::Capa | Papel::GrupoDeCapas
    )
}

/// El texto con formato de una nota no sale: si no trae el sencillo, se queda sin nada.
fn pierde_su_texto(documento: &Document, nota: &Dictionary) -> bool {
    let texto = |clave: &[u8]| Some(resolver(documento, nota.get(clave).ok()?));
    let sencillo = texto(b"Contents").and_then(|sencillo| sencillo.as_str().ok());
    let completo = match texto(b"RC") {
        Some(Object::String(bytes, _)) => Some(Cow::Borrowed(bytes.as_slice())),
        Some(Object::Stream(flujo)) => completo(documento, flujo),
        _ => None,
    };
    sencillo.is_none_or(<[u8]>::is_empty) && completo.is_some_and(|completo| dice_algo(&completo))
}

/// Si hay algo que leer fuera de sus etiquetas.
fn dice_algo(marcado: &[u8]) -> bool {
    let mut en_etiqueta = false;
    let sin_letras = |byte: u8| {
        byte.is_ascii_whitespace() || matches!(byte, 0 | 0xEF | 0xBB | 0xBF | 0xFE | 0xFF)
    };
    marcado.iter().any(|&byte| {
        let abre_o_cierra = matches!(byte, b'<' | b'>');
        if abre_o_cierra {
            en_etiqueta = byte == b'<';
        }
        !abre_o_cierra && !en_etiqueta && !sin_letras(byte)
    })
}

fn referencias_en(
    documento: &Document,
    diccionario: Option<&Dictionary>,
    clave: &[u8],
) -> Vec<ObjectId> {
    diccionario
        .and_then(|d| d.get(clave).ok())
        .and_then(|lista| documento.dereference(lista).ok())
        .and_then(|(_, lista)| lista.as_array().ok())
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_reference().ok())
        .collect()
}

// Muchas páginas pueden compartir una lista de anotaciones: cada lista se lee una vez.
fn anotaciones_de(documento: &Document, paginas: &[ObjectId]) -> Vec<ObjectId> {
    let mut vistas = HashSet::new();
    paginas
        .iter()
        .filter_map(|&pagina| {
            let lista = documento.get_dictionary(pagina).ok()?.get(b"Annots").ok()?;
            documento.dereference(lista).ok()
        })
        .filter(|(id, _)| id.is_none_or(|id| vistas.insert(id)))
        .filter_map(|(_, lista)| lista.as_array().ok())
        .flatten()
        .filter_map(|x| x.as_reference().ok())
        .collect()
}

// Seguir uno de estos arrastraría páginas que nadie eligió.
fn es_del_arbol(objeto: &Object) -> bool {
    matches!(objeto.type_name(), Ok(b"Page" | b"Pages" | b"Catalog"))
}

fn grados(documento: &Document, rotacion: Option<Object>) -> i64 {
    rotacion
        .and_then(|valor| {
            let (_, valor) = documento.dereference(&valor).ok()?;
            valor.as_float().ok()
        })
        .map_or(0, |grados| (grados as i64).rem_euclid(360))
}

fn cambiar_de_pagina(anotacion: &mut Object, pagina: ObjectId) {
    if let Object::Dictionary(diccionario) = anotacion
        && diccionario.has(b"P")
    {
        diccionario.set("P", pagina);
    }
}

// lopdf compara cada byte de una cadena literal con todos los que escapa: en hexadecimal no escapa nada.
fn cadena(bytes: &[u8], formato: StringFormat) -> Object {
    let escapes = bytes
        .iter()
        .filter(|&&byte| matches!(byte, b'(' | b')' | b'\\' | b'\r'))
        .count();
    let formato = if escapes > ESCAPES_DE_UNA_CADENA {
        StringFormat::Hexadecimal
    } else {
        formato
    };
    Object::String(bytes.to_vec(), formato)
}

// Un vector que crece pide cada vez el doble: con dos escaneos de 100 MB pasaba de 1.5 GB.
fn peso_estimado(documento: &Document) -> usize {
    const POR_OBJETO: usize = 256;
    let flujos = documento
        .objects
        .values()
        .filter_map(|o| o.as_stream().ok());
    let contenidos: usize = flujos.map(|flujo| flujo.content.len()).sum();
    contenidos + POR_OBJETO * documento.objects.len()
}

pub fn guardar(mut armado: Armado) -> Resultado<Vec<u8>> {
    let mut bytes = Vec::with_capacity(peso_estimado(&armado.documento));
    armado
        .documento
        .save_modern(&mut bytes)
        .map_err(|_| DEMASIADO_GRANDE)?;
    Ok(bytes)
}

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use crate::errores::{CON_CONTRASENA, NO_ES_PDF};
    use crate::lectura::hijo;
    use lopdf::{EncryptionState, EncryptionVersion, Permissions};
    use std::time::Instant;

    pub fn base(total: usize) -> (Document, Vec<ObjectId>) {
        let mut documento = Document::with_version("1.7");
        let arbol = documento.new_object_id();
        let paginas: Vec<ObjectId> = (1..=total)
            .map(|n| {
                let contenido = documento.add_object(flujo(&format!("pagina {n}")));
                documento.add_object(
                    dictionary! { "Type" => "Page", "Parent" => arbol, "Contents" => contenido },
                )
            })
            .collect();
        let caja = vec![0.into(), 0.into(), 600.into(), 800.into()];
        let hijos = lista(&paginas);
        documento.objects.insert(
            arbol,
            dictionary! { "Type" => "Pages", "Count" => total as i64, "Kids" => hijos, "MediaBox" => caja }
                .into(),
        );
        let catalogo = documento.add_object(dictionary! { "Type" => "Catalog", "Pages" => arbol });
        documento.trailer.set("Root", catalogo);
        (documento, paginas)
    }

    pub fn bytes(documento: &mut Document) -> Vec<u8> {
        let mut bytes = Vec::new();
        documento.save_to(&mut bytes).unwrap();
        bytes
    }

    impl Fuente {
        /// Los contenidos de la hoja, ya sin comprimir y uno tras otro.
        pub fn contenido(&self, hoja: ObjectId) -> Vec<u8> {
            let contenidos = self.documento.get_page_contents(hoja);
            let contenidos = contenidos.into_iter().filter_map(|id| {
                let flujo = self.documento.get_object(id).ok()?.as_stream().ok()?;
                Some(completo(&self.documento, flujo)?.into_owned())
            });
            contenidos.collect::<Vec<_>>().join(&b' ')
        }

        pub fn con_otra_herencia(&self) -> impl Iterator<Item = String> {
            let dudosas = self.dudosas.iter();
            dudosas.map(|hoja| format!("hoja {hoja:?}: hereda otra cosa"))
        }
    }

    /// Con la lista que saldría de un árbol sano; la de verdad la hace el que dibuja.
    pub fn abrir(bytes: &[u8]) -> Resultado<Fuente> {
        let cargado = cargar(bytes)?;
        Fuente::abrir(bytes, cargado.documento.page_iter().collect())
    }

    fn flujo(texto: &str) -> Stream {
        Stream::new(Dictionary::new(), texto.as_bytes().to_vec())
    }

    fn lista(ids: &[ObjectId]) -> Vec<Object> {
        ids.iter().map(|&id| id.into()).collect()
    }

    fn texto_de(texto: &str) -> Object {
        Object::string_literal(texto)
    }

    fn poner(documento: &mut Document, id: ObjectId, clave: &str, valor: impl Into<Object>) {
        documento.get_dictionary_mut(id).unwrap().set(clave, valor);
    }

    fn catalogo_de(documento: &Document) -> ObjectId {
        documento
            .trailer
            .get(b"Root")
            .unwrap()
            .as_reference()
            .unwrap()
    }

    fn liga(documento: &mut Document, clave: &str, valor: Object) -> ObjectId {
        let mut liga = dictionary! { "Type" => "Annot", "Subtype" => "Link" };
        liga.set(clave, valor);
        documento.add_object(liga)
    }

    fn a_pagina(pagina: ObjectId) -> Object {
        vec![pagina.into(), "Fit".into()].into()
    }

    fn eleccion(archivo: usize, pagina: usize, giro: i64) -> Eleccion {
        Eleccion {
            archivo,
            pagina,
            giro,
        }
    }

    fn fuente(documento: Document) -> Fuente {
        let hojas = documento.page_iter().collect();
        Fuente::de_documento(documento, hojas).unwrap()
    }

    fn armar(fuentes: Vec<Fuente>, elegidas: &[Eleccion]) -> Resultado<Armado> {
        let mut fuentes: Vec<Option<Fuente>> = fuentes.into_iter().map(Some).collect();
        super::armar(&mut fuentes, elegidas, |_| false)
    }

    fn armar_uno(documento: Document, paginas: &[usize]) -> Armado {
        let elegidas: Vec<Eleccion> = paginas.iter().map(|&n| eleccion(0, n, 0)).collect();
        armar(vec![fuente(documento)], &elegidas).unwrap()
    }

    fn pagina(armado: &Armado, n: usize) -> &Dictionary {
        armado.documento.get_dictionary(armado.paginas[n]).unwrap()
    }

    fn valor<'a>(documento: &'a Document, diccionario: &'a Dictionary, clave: &str) -> &'a Object {
        let valor = diccionario.get(clave.as_bytes()).unwrap();
        documento.dereference(valor).unwrap().1
    }

    fn anotaciones(armado: &Armado, n: usize) -> Vec<ObjectId> {
        valor(&armado.documento, pagina(armado, n), "Annots")
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_reference().unwrap())
            .collect()
    }

    fn destino(documento: &Document, anotacion: ObjectId) -> ObjectId {
        let liga = documento.get_dictionary(anotacion).unwrap();
        let destino = valor(documento, liga, "Dest").as_array().unwrap();
        destino[0].as_reference().unwrap()
    }

    fn textos(armado: &Armado) -> Vec<String> {
        (0..armado.paginas.len())
            .map(|n| {
                let contenido = valor(&armado.documento, pagina(armado, n), "Contents");
                String::from_utf8(contenido.as_stream().unwrap().content.clone()).unwrap()
            })
            .collect()
    }

    fn contiene(documento: &Document, buscado: &str) -> bool {
        format!("{:?}", documento.objects).contains(buscado)
            || documento.objects.values().any(|objeto| {
                objeto.as_stream().is_ok_and(|flujo| {
                    flujo
                        .content
                        .windows(buscado.len())
                        .any(|trozo| trozo == buscado.as_bytes())
                })
            })
    }

    fn del_tipo(documento: &Document, tipo: &[u8]) -> usize {
        documento
            .objects
            .values()
            .filter(|objeto| objeto.type_name().ok() == Some(tipo))
            .count()
    }

    pub fn cifrado(clave: &str) -> Document {
        let (mut documento, _) = base(1);
        let id = texto_de("0123456789abcdef");
        documento.trailer.set("ID", vec![id.clone(), id]);
        let estado = EncryptionState::try_from(EncryptionVersion::V2 {
            document: &documento,
            owner_password: "dueno",
            user_password: clave,
            key_length: 128,
            permissions: Permissions::all(),
        })
        .unwrap();
        documento.encrypt(&estado).unwrap();
        documento
    }

    #[test]
    fn lo_que_no_es_pdf_es_menos_uno() {
        for basura in [&b""[..], b"hola", b"%PDF-1.7\n"] {
            assert_eq!(abrir(basura).err(), Some(NO_ES_PDF));
        }
    }

    #[test]
    fn con_contrasena_es_menos_dos_y_la_vacia_abre_sin_cifrado() {
        assert_eq!(
            abrir(&bytes(&mut cifrado("secreta"))).err(),
            Some(CON_CONTRASENA)
        );
        let abierto = abrir(&bytes(&mut cifrado(""))).unwrap();
        let armado = armar(vec![abierto], &[eleccion(0, 1, 0)]).unwrap();
        assert_eq!(textos(&armado), ["pagina 1"]);
        let salida = Document::load_mem(&guardar(armado).unwrap()).unwrap();
        assert!(!salida.trailer.has(b"Encrypt"));
    }

    #[test]
    fn sin_paginas_es_menos_siete() {
        let (mut documento, _) = base(0);
        assert_eq!(abrir(&bytes(&mut documento)).err(), Some(SIN_PAGINAS));
    }

    #[test]
    fn cada_pagina_recibe_lo_que_hereda_aunque_el_arbol_haga_circulo() {
        let (mut documento, paginas) = base(2);
        let raiz = documento
            .get_dictionary(paginas[0])
            .unwrap()
            .get(b"Parent")
            .unwrap()
            .as_reference()
            .unwrap();
        let medio = documento.add_object(dictionary! {
            "Type" => "Pages", "Parent" => raiz, "Count" => 2, "Kids" => lista(&paginas),
            "CropBox" => vec![10.into(), 10.into(), 500.into(), 700.into()],
        });
        poner(&mut documento, raiz, "Kids", vec![medio.into()]);
        poner(&mut documento, raiz, "Parent", medio);
        poner(&mut documento, raiz, "Rotate", 90);
        poner(
            &mut documento,
            raiz,
            "Resources",
            dictionary! { "ProcSet" => vec![] },
        );
        for &id in &paginas {
            poner(&mut documento, id, "Parent", medio);
        }
        poner(
            &mut documento,
            paginas[1],
            "MediaBox",
            vec![0.into(), 0.into(), 100.into(), 100.into()],
        );

        let abierto = fuente(documento);

        let de = |n: usize| {
            abierto
                .documento
                .get_dictionary(abierto.paginas[n])
                .unwrap()
        };
        for n in 0..2 {
            assert_eq!(de(n).get(b"Rotate").unwrap().as_i64().unwrap(), 90);
            assert!(de(n).has(b"CropBox"));
        }
        assert_eq!(
            de(0).get(b"Resources").unwrap().as_reference().unwrap(),
            de(1).get(b"Resources").unwrap().as_reference().unwrap()
        );
        let alto = |n: usize| {
            let caja = de(n).get(b"MediaBox").unwrap().as_array().unwrap();
            caja[3].as_i64().unwrap()
        };
        assert_eq!((alto(0), alto(1)), (800, 100));
    }

    #[test]
    fn los_destinos_con_nombre_quedan_directos_y_los_que_no_existen_se_quitan() {
        let (mut documento, paginas) = base(2);
        let ir = |nombre: Object| dictionary! { "S" => "GoTo", "D" => nombre };
        let aparte = documento.add_object(texto_de("dos"));
        let ligas = [
            liga(&mut documento, "Dest", "uno".into()),
            liga(&mut documento, "A", ir(texto_de("dos")).into()),
            liga(&mut documento, "Dest", texto_de("tres")),
            liga(&mut documento, "A", ir(texto_de("tres")).into()),
            liga(&mut documento, "Dest", aparte.into()),
        ];
        poner(&mut documento, paginas[0], "Annots", lista(&ligas));
        let raiz = documento.new_object_id();
        let hoja = documento.add_object(dictionary! {
            "Names" => vec![texto_de("dos"), dictionary! { "D" => a_pagina(paginas[1]) }.into()],
            "Kids" => vec![raiz.into()],
        });
        documento
            .objects
            .insert(raiz, dictionary! { "Kids" => vec![hoja.into()] }.into());
        let catalogo = catalogo_de(&documento);
        poner(
            &mut documento,
            catalogo,
            "Names",
            dictionary! { "Dests" => raiz },
        );
        poner(
            &mut documento,
            catalogo,
            "Dests",
            dictionary! { "uno" => a_pagina(paginas[1]) },
        );

        let abierto = fuente(documento);

        let de = |n: usize| abierto.documento.get_dictionary(ligas[n]).unwrap();
        let accion = |n: usize| de(n).get(b"A").unwrap().as_dict().unwrap();
        assert_eq!(destino(&abierto.documento, ligas[0]), paginas[1]);
        let directo = accion(1).get(b"D").unwrap().as_array().unwrap();
        assert_eq!(directo[0].as_reference().unwrap(), paginas[1]);
        assert!(!de(2).has(b"Dest"));
        assert!(!accion(3).has(b"D"));
        assert_eq!(destino(&abierto.documento, ligas[4]), paginas[1]);
    }

    #[test]
    fn arma_en_el_orden_pedido_desde_varios_archivos() {
        let (mut otro, paginas) = base(1);
        let contenido = otro.add_object(flujo("del otro"));
        poner(&mut otro, paginas[0], "Contents", contenido);
        let fuentes = vec![fuente(base(3).0), fuente(otro)];
        let elegidas = [(0, 3), (1, 1), (0, 1), (0, 3)].map(|(a, p)| eleccion(a, p, 0));

        let armado = armar(fuentes, &elegidas).unwrap();

        assert_eq!(
            textos(&armado),
            ["pagina 3", "del otro", "pagina 1", "pagina 3"]
        );
        assert_ne!(armado.paginas[0], armado.paginas[3]);
        assert_eq!(del_tipo(&armado.documento, b"Page"), 4);
        assert!(!contiene(&armado.documento, "pagina 2"));
    }

    #[test]
    fn una_pagina_repetida_tiene_sus_propias_anotaciones() {
        let (mut documento, paginas) = base(1);
        let marca = documento.new_object_id();
        let globo = documento
            .add_object(dictionary! { "Subtype" => "Popup", "Parent" => marca, "P" => paginas[0] });
        documento.objects.insert(
            marca,
            dictionary! { "Subtype" => "Text", "Popup" => globo, "P" => paginas[0] }.into(),
        );
        let propia = liga(&mut documento, "Dest", a_pagina(paginas[0]));
        poner(&mut documento, propia, "P", paginas[0]);
        let suelta = dictionary! { "Subtype" => "Square", "P" => paginas[0] };
        let mut anotadas = lista(&[marca, globo, propia]);
        anotadas.push(suelta.into());
        poner(&mut documento, paginas[0], "Annots", anotadas);

        let armado = armar_uno(documento, &[1, 1]);

        let en = |n: usize| {
            valor(&armado.documento, pagina(&armado, n), "Annots")
                .as_array()
                .unwrap()
        };
        for n in 0..2 {
            let [marca, globo, liga] = [0, 1, 2].map(|i| en(n)[i].as_reference().unwrap());
            let leer = |id| armado.documento.get_dictionary(id).unwrap();
            let apunta = |id, clave: &str| leer(id).get(clave.as_bytes()).unwrap().clone();
            assert_eq!(apunta(marca, "Popup"), globo.into());
            assert_eq!(apunta(globo, "Parent"), marca.into());
            for id in [marca, globo, liga] {
                assert_eq!(apunta(id, "P"), armado.paginas[n].into());
            }
            assert_eq!(
                en(n)[3].as_dict().unwrap().get(b"P").unwrap(),
                &armado.paginas[n].into()
            );
            assert_eq!(destino(&armado.documento, liga), armado.paginas[0]);
        }
        for (primera, segunda) in en(0).iter().zip(en(1)).take(3) {
            assert_ne!(primera, segunda);
        }
    }

    #[test]
    fn las_ligas_apuntan_a_la_copia_y_no_arrastran_paginas_fuera() {
        let (mut documento, paginas) = base(3);
        let ligas = [
            liga(&mut documento, "Dest", a_pagina(paginas[2])),
            liga(&mut documento, "Dest", a_pagina(paginas[1])),
        ];
        poner(&mut documento, paginas[0], "Annots", lista(&ligas));
        let catalogo = catalogo_de(&documento);
        poner(&mut documento, catalogo, "Outlines", dictionary! {});
        documento
            .trailer
            .set("Info", dictionary! { "Author" => texto_de("AUTOR") });

        let armado = armar_uno(documento, &[1, 3]);

        let salen = anotaciones(&armado, 0);
        assert_eq!(destino(&armado.documento, salen[0]), armado.paginas[1]);
        let perdido = destino(&armado.documento, salen[1]);
        assert!(!armado.documento.objects.contains_key(&perdido));
        assert_eq!(del_tipo(&armado.documento, b"Page"), 2);
        assert!(!contiene(&armado.documento, "pagina 2"));
        assert!(!contiene(&armado.documento, "AUTOR"));
        let catalogo = armado.documento.catalog().unwrap();
        let claves: Vec<&[u8]> = catalogo.iter().map(|(clave, _)| clave.as_slice()).collect();
        assert_eq!(claves, [&b"Type"[..], b"Pages"]);
        assert!(!armado.documento.trailer.has(b"Info"));
    }

    #[test]
    fn un_campo_llega_sin_las_casillas_ni_las_anotaciones_de_paginas_fuera() {
        let (mut documento, paginas) = base(2);
        let campo = documento.new_object_id();
        let apariencia = documento.add_object(flujo("casilla de la pagina fuera"));
        let casilla = |ap: Option<ObjectId>| {
            let mut casilla = dictionary! { "Subtype" => "Widget", "Parent" => campo };
            if let Some(ap) = ap {
                casilla.set("AP", dictionary! { "N" => ap });
            }
            casilla
        };
        let propia = documento.add_object(casilla(None));
        let ajena = documento.add_object(casilla(Some(apariencia)));
        let nota = documento.add_object(
            dictionary! { "Subtype" => "Text", "Contents" => texto_de("nota de la pagina fuera") },
        );
        documento.objects.insert(
            campo,
            dictionary! { "FT" => "Tx", "V" => texto_de("valor"), "Kids" => lista(&[propia, ajena]) }
                .into(),
        );
        let boton = documento.add_object(dictionary! {
            "Subtype" => "Widget",
            "A" => dictionary! { "S" => "Hide", "T" => lista(&[nota, ajena, campo]) },
        });
        poner(
            &mut documento,
            paginas[0],
            "Annots",
            lista(&[propia, boton]),
        );
        poner(&mut documento, paginas[1], "Annots", lista(&[ajena, nota]));

        let armado = armar_uno(documento, &[1]);

        let propia = anotaciones(&armado, 0)[0];
        let propia = armado.documento.get_dictionary(propia).unwrap();
        let campo = valor(&armado.documento, propia, "Parent")
            .as_dict()
            .unwrap();
        assert_eq!(campo.get(b"V").unwrap(), &texto_de("valor"));
        assert!(!campo.has(b"Kids"));
        assert!(!contiene(&armado.documento, "de la pagina fuera"));
        assert!(!contiene(&armado.documento, "pagina 2"));
    }

    #[test]
    fn un_flujo_que_se_copia_varias_veces_no_se_queda_vacio() {
        let armado = |sigue: bool| {
            let (mut documento, paginas) = base(1);
            // Es el contenido de la hoja y también el dibujo de su nota.
            let dibujo = documento.add_object(flujo("la nota"));
            let nota = dictionary! { "Subtype" => "Stamp", "AP" => dictionary! { "N" => dibujo } };
            let nota = documento.add_object(nota);
            poner(&mut documento, paginas[0], "Annots", vec![nota.into()]);
            poner(&mut documento, paginas[0], "Contents", dibujo);
            let elegidas = [0, 90, 180].map(|giro| eleccion(0, 1, giro));
            super::armar(&mut [Some(fuente(documento))], &elegidas, |_| sigue).unwrap()
        };
        for sigue in [true, false] {
            let armado = armado(sigue);
            assert_eq!(textos(&armado), ["la nota"; 3]);
            for hoja in 0..3 {
                let nota = armado.documento.get_object(anotaciones(&armado, hoja)[0]);
                let dibujo = hijo(&armado.documento, nota.unwrap().as_dict().unwrap(), b"AP");
                let dibujo = dibujo.unwrap().get_deref(b"N", &armado.documento).unwrap();
                assert_eq!(dibujo.as_stream().unwrap().content, b"la nota");
            }
        }
    }

    #[test]
    fn el_giro_se_suma_al_que_traia() {
        let girada = |traia: Object, giro: i64| {
            let (mut documento, paginas) = base(1);
            poner(&mut documento, paginas[0], "Rotate", traia);
            let armado = armar(vec![fuente(documento)], &[eleccion(0, 1, giro)]).unwrap();
            pagina(&armado, 0).get(b"Rotate").unwrap().as_i64().unwrap()
        };
        assert_eq!(girada(270.into(), 180), 90);
        assert_eq!(girada((-90).into(), 0), 270);
        assert_eq!(girada(Object::Real(90.0), 90), 180);
        assert!((0..360).contains(&girada(i64::MAX.into(), 270)));
    }

    #[test]
    fn lo_compartido_se_copia_una_sola_vez() {
        let (mut documento, paginas) = base(3);
        let letra = documento.add_object(dictionary! { "Type" => "Font" });
        let recursos = dictionary! { "Font" => dictionary! { "F1" => letra } };
        let recursos = documento.add_object(recursos);
        for &id in &paginas {
            poner(&mut documento, id, "Resources", recursos);
        }

        let armado = armar_uno(documento, &[1, 2, 3, 1]);

        assert_eq!(del_tipo(&armado.documento, b"Font"), 1);
        let usados: HashSet<ObjectId> = (0..4)
            .map(|n| pagina(&armado, n).get(b"Resources").unwrap())
            .map(|x| x.as_reference().unwrap())
            .collect();
        assert_eq!(usados.len(), 1);
    }

    fn con_capas(nombres: [&str; 2], vista: impl Fn(&[ObjectId]) -> Dictionary) -> Fuente {
        let (mut documento, _) = base(1);
        let capas = nombres
            .map(|n| documento.add_object(dictionary! { "Type" => "OCG", "Name" => texto_de(n) }));
        let propiedades = dictionary! { "OCGs" => lista(&capas), "D" => vista(&capas) };
        let catalogo = catalogo_de(&documento);
        poner(&mut documento, catalogo, "OCProperties", propiedades);
        fuente(documento)
    }

    #[test]
    fn las_capas_apagadas_siguen_apagadas() {
        let fuentes = vec![
            con_capas(["a", "b"], |capas| {
                dictionary! { "OFF" => lista(&capas[1..]) }
            }),
            con_capas(["c", "d"], |capas| {
                dictionary! { "BaseState" => "OFF", "ON" => lista(&capas[..1]) }
            }),
        ];

        let armado = armar(fuentes, &[eleccion(0, 1, 0), eleccion(1, 1, 0)]).unwrap();

        let documento = &armado.documento;
        let catalogo = documento.catalog().unwrap();
        let propiedades = valor(documento, catalogo, "OCProperties")
            .as_dict()
            .unwrap();
        let vista = valor(documento, propiedades, "D").as_dict().unwrap();
        let nombres = |diccionario, clave| -> Vec<String> {
            referencias_en(documento, Some(diccionario), clave)
                .iter()
                .map(|&id| {
                    let capa = documento.get_dictionary(id).unwrap();
                    String::from_utf8(capa.get(b"Name").unwrap().as_str().unwrap().to_vec())
                        .unwrap()
                })
                .collect()
        };
        assert_eq!(nombres(propiedades, b"OCGs"), ["a", "b", "c", "d"]);
        assert_eq!(nombres(vista, b"ON"), ["c"]);
        assert_eq!(nombres(vista, b"OFF"), ["b", "d"]);
    }

    #[test]
    fn lo_que_no_se_puede_armar_da_error() {
        let falla = |elegidas: &[Eleccion]| armar(vec![fuente(base(3).0)], elegidas).err();
        assert_eq!(falla(&[]), Some(SIN_PAGINAS));
        for mala in [(0, 0, 0), (0, 4, 0), (1, 1, 0), (0, 1, 45), (0, 1, 360)] {
            let elegidas = [eleccion(0, 1, 0), eleccion(mala.0, mala.1, mala.2)];
            assert_eq!(falla(&elegidas), Some(SIN_ESA_PAGINA));
        }
    }

    #[test]
    fn los_circulos_y_las_cadenas_largas_de_referencias_terminan() {
        let (mut documento, paginas) = base(1);
        let respuesta = |a: ObjectId| dictionary! { "Subtype" => "Text", "IRT" => a };
        let ultimo = documento.new_object_id();
        let mut siguiente = ultimo;
        for _ in 0..100_000 {
            siguiente = documento.add_object(respuesta(siguiente));
        }
        documento
            .objects
            .insert(ultimo, respuesta(siguiente).into());
        let consigo = documento.new_object_id();
        documento.objects.insert(consigo, consigo.into());
        poner(&mut documento, paginas[0], "Annots", vec![siguiente.into()]);
        poner(&mut documento, paginas[0], "Group", consigo);

        let armado = armar_uno(documento, &[1]);

        assert!(armado.documento.objects.len() > 100_000);
        guardar(armado).unwrap();
    }

    #[test]
    fn guardar_escribe_en_hexadecimal_las_cadenas_que_lopdf_tardaria_en_escapar() {
        let (mut documento, paginas) = base(1);
        let larga = "\\(".repeat(100_000);
        let notas = [larga.as_str(), "(corta)"]
            .map(|texto| dictionary! { "Subtype" => "Text", "Contents" => texto_de(texto) }.into());
        poner(&mut documento, paginas[0], "Annots", notas.to_vec());

        let salida = guardar(armar_uno(documento, &[1])).unwrap();

        let leido = Document::load_mem(&salida).unwrap();
        let id = leido.page_iter().next().unwrap();
        let pagina = leido.get_dictionary(id).unwrap();
        let notas = pagina.get(b"Annots").unwrap().as_array().unwrap();
        let escritos = [0, 1].map(|nota| notas[nota].as_dict().unwrap().get(b"Contents").unwrap());
        assert_eq!(
            escritos[0],
            &Object::String(larga.into_bytes(), StringFormat::Hexadecimal)
        );
        assert_eq!(escritos[1], &texto_de("(corta)"));
    }

    // Lo mismo que genera `docs/pruebas-tecnicas/rust/archivos.mjs`.
    fn como_la_prueba_tecnica(total: usize, ligas: i64) -> Vec<u8> {
        let (mut documento, paginas) = base(total);
        let letra = documento.add_object(
            dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" },
        );
        let recursos = dictionary! { "Font" => dictionary! { "F1" => letra } };
        let recursos = documento.add_object(recursos);
        for (i, &id) in paginas.iter().enumerate() {
            let renglones: String = (0..45)
                .map(|k| format!("(Linea {k} de la pagina {i}: documento de prueba con texto corrido para medir) Tj 0 -15 Td\n"))
                .collect();
            let mut contenido = flujo(&format!(
                "BT /F1 14 Tf 40 770 Td (PUBLICO {i}) Tj /F1 10 Tf 0 -25 Td\n{renglones}ET"
            ));
            contenido.compress().unwrap();
            let donde = documento.get_dictionary(id).unwrap().get(b"Contents");
            let donde = donde.unwrap().as_reference().unwrap();
            documento.objects.insert(donde, contenido.into());
            poner(&mut documento, id, "Resources", recursos);
            let notas: Vec<Object> = (0..ligas)
                .map(|k| {
                    let caja: Vec<Object> =
                        vec![k.into(), k.into(), (k + 9).into(), (k + 9).into()];
                    let nota = liga(&mut documento, "Dest", a_pagina(paginas[i.min(1)]));
                    poner(&mut documento, nota, "Rect", caja);
                    poner(
                        &mut documento,
                        nota,
                        "Border",
                        vec![0.into(), 0.into(), 0.into()],
                    );
                    nota.into()
                })
                .collect();
            if !notas.is_empty() {
                poner(&mut documento, id, "Annots", notas);
            }
        }
        bytes(&mut documento)
    }

    #[test]
    #[ignore = "medición: cargo test --release -p armar -- --ignored --nocapture medir"]
    fn medir() {
        for (nombre, ligas) in [("texto", 0), ("ligas", 20)] {
            let entrada = como_la_prueba_tecnica(2_000, ligas);
            let elegidas: Vec<Eleccion> = (1..=2_000).map(|n| eleccion(0, n, 0)).collect();
            println!("{nombre}: entrada de {} bytes", entrada.len());
            for _ in 0..7 {
                let inicio = Instant::now();
                let abierto = vec![abrir(&entrada).unwrap()];
                let abrir = inicio.elapsed();
                let armado = armar(abierto, &elegidas).unwrap();
                let armar = inicio.elapsed() - abrir;
                let salida = guardar(armado).unwrap();
                let guardar = inicio.elapsed() - abrir - armar;
                println!(
                    "{nombre}: abrir {abrir:.0?} · armar {armar:.0?} · guardar {guardar:.0?} · {} bytes",
                    salida.len()
                );
            }
        }
    }
}
