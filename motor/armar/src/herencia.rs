//! Lo que cada hoja recibe de los nodos del árbol que llevan a ella, como lo recibe el que dibuja.
use crate::errores::{DEMASIADO_GRANDE, Resultado};
use crate::lectura::{self, diccionario, nombre, numero, resolver};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{HashMap, HashSet};
use std::{ptr, slice};

const HEREDABLES: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

/// Por cada clave, su lugar en `Arbol::valores`.
type Recibido = [Option<usize>; HEREDABLES.len()];

struct Arbol<'a> {
    valores: Vec<&'a Object>,
    /// Lo que recibe cada una, y si por su `/Parent` recibiría lo mismo.
    hojas: HashMap<ObjectId, (Recibido, bool)>,
    /// Las que dio el que dibuja.
    de_la_lista: HashSet<ObjectId>,
    perdidos: &'a HashSet<ObjectId>,
    /// Si falta una parte que el que dibuja quizá sí leyó.
    incompleto: bool,
}

struct Nodo<'a> {
    /// `None` si viene escrito dentro de su padre.
    id: Option<ObjectId>,
    hijos: slice::Iter<'a, Object>,
    recibido: Recibido,
    /// Si por los `/Parent` se sube por donde se bajó, y nada de lo que hay en el camino es inválido.
    derecho: bool,
}

impl<'a> Arbol<'a> {
    /// Con el mismo orden de hayro: a lo que se llega por dos caminos le toca el primero.
    fn de(documento: &'a Document, hojas: &[ObjectId], perdidos: &'a HashSet<ObjectId>) -> Self {
        let mut arbol = Self {
            valores: Vec::new(),
            hojas: HashMap::new(),
            de_la_lista: hojas.iter().copied().collect(),
            perdidos,
            incompleto: false,
        };
        let raiz = documento.catalog().and_then(|raiz| raiz.get(b"Pages"));
        let raiz = raiz.and_then(Object::as_reference).ok();
        arbol.incompleto = raiz.is_some_and(|raiz| perdidos.contains(&raiz));
        let nodo = raiz.and_then(|raiz| diccionario(documento.objects.get(&raiz)?));
        let mut vistos: HashSet<ObjectId> = raiz.into_iter().collect();
        let entrada = nodo.and_then(|nodo| {
            let derecho = !nodo.has(b"Parent");
            arbol.entrar(documento, nodo, raiz, (Recibido::default(), derecho))
        });
        let mut pila: Vec<Nodo> = entrada.into_iter().collect();
        while let Some(nodo) = pila.last_mut() {
            let Some(hijo) = nodo.hijos.next() else {
                pila.pop();
                continue;
            };
            let id = hijo.as_reference().ok();
            if id.is_some_and(|id| !vistos.insert(id)) {
                continue;
            }
            // Una hoja perdida no le quita nada a las demás; un nodo, sí.
            arbol.incompleto |=
                id.is_some_and(|id| perdidos.contains(&id) && !arbol.de_la_lista.contains(&id));
            let suyo = id.map_or(Some(hijo), |id| documento.objects.get(&id));
            let Some(suyo) = suyo.and_then(diccionario) else {
                continue;
            };
            let padre = suyo.get(b"Parent").and_then(Object::as_reference).ok();
            let recibe = (
                nodo.recibido,
                nodo.derecho && padre.is_some() && padre == nodo.id,
            );
            if nombre(documento, suyo, b"Type") == Some(b"Pages") {
                pila.extend(arbol.entrar(documento, suyo, id, recibe));
            } else if let Some(id) = id {
                arbol.hojas.insert(id, recibe);
            }
        }
        arbol
    }

    fn entrar(
        &mut self,
        documento: &'a Document,
        nodo: &'a Dictionary,
        id: Option<ObjectId>,
        (mut recibido, mut derecho): (Recibido, bool),
    ) -> Option<Nodo<'a>> {
        let perdio = |clave: &[u8]| se_perdio(nodo, clave, self.perdidos);
        let hijos = nodo.get(b"Kids").ok()?;
        let sin_lista = hijos
            .as_reference()
            .is_ok_and(|id| self.perdidos.contains(&id));
        self.incompleto |= sin_lista || HEREDABLES.into_iter().any(perdio);
        let hijos = a_un_paso(documento, hijos).as_array();
        let hijos = hijos.ok()?.iter();
        for (lugar, clave) in recibido.iter_mut().zip(HEREDABLES) {
            if let Some(valor) = propio(documento, nodo, clave) {
                *lugar = Some(self.valores.len());
                self.valores.push(valor);
            } else {
                derecho &= !nodo.has(clave);
            }
        }
        Some(Nodo {
            id,
            hijos,
            recibido,
            derecho,
        })
    }
}

/// Le pone a cada hoja lo que hereda. Devuelve las que por `/Parent`, que es lo que siguen Chrome y Firefox, tendrían otra cosa.
/// También las que pasan por algo de `perdidos`.
pub fn heredar(
    documento: &mut Document,
    hojas: &[ObjectId],
    perdidos: &HashSet<ObjectId>,
) -> Resultado<HashSet<ObjectId>> {
    // El /Size del archivo puede mentir: los números nuevos salen de los objetos que sí hay.
    documento.max_id = documento.objects.keys().next_back().map_or(0, |id| id.0);
    let arbol = Arbol::de(documento, hojas, perdidos);
    let mut distintas = HashSet::new();
    let mut por_poner = Vec::new();
    for &id in hojas {
        let Ok(hoja) = documento.get_dictionary(id) else {
            continue;
        };
        let recibe = arbol.hojas.get(&id).copied();
        // Si hay árbol pero a esta no se llega, el que dibuja recorrió otro.
        if arbol.incompleto || recibe.is_none() && !arbol.hojas.is_empty() {
            distintas.insert(id);
        }
        let (recibido, derecho) = recibe.unwrap_or_default();
        for (clave, lugar) in HEREDABLES.into_iter().zip(recibido) {
            let suyo = propio(documento, hoja, clave);
            let heredado = lugar.filter(|_| suyo.is_none());
            por_poner.extend(heredado.map(|lugar| (id, clave, lugar)));
            if suyo.is_some() || derecho && !hoja.has(clave) {
                continue;
            }
            let queda = heredado.map(|lugar| arbol.valores[lugar]);
            if se_perdio(hoja, clave, perdidos)
                || !es_lo_mismo(documento, queda, lectura::heredado(documento, hoja, clave))
            {
                distintas.insert(id);
            }
        }
    }
    let mut valores: Vec<Object> = arbol.valores.into_iter().cloned().collect();
    for (hoja, clave, lugar) in por_poner {
        let valor = &mut valores[lugar];
        // Lo grande pasa a un objeto aparte: así mil hojas comparten una copia en vez de repetirla.
        if !se_repite_barato(valor) {
            let aparte = documento.try_new_object_id();
            let aparte = aparte.map_err(|_| DEMASIADO_GRANDE)?;
            let grande = std::mem::replace(valor, aparte.into());
            documento.objects.insert(aparte, grande);
        }
        if let Ok(hoja) = documento.get_dictionary_mut(hoja) {
            hoja.set(clave, valor.clone());
        }
    }
    Ok(distintas)
}

/// Como hayro, que no sigue una referencia que lleva a otra.
pub fn a_un_paso<'a>(documento: &'a Document, valor: &'a Object) -> &'a Object {
    match valor {
        Object::Reference(id) => documento.objects.get(id).unwrap_or(&Object::Null),
        directo => directo,
    }
}

fn se_perdio(de: &Dictionary, clave: &[u8], perdidos: &HashSet<ObjectId>) -> bool {
    let mut perdido = false;
    lectura::recorrer(de.get(clave).ok(), |valor| {
        perdido |= valor.as_reference().is_ok_and(|id| perdidos.contains(&id));
    });
    perdido
}

/// El de `de`, si hayro lo aceptaría. Si no, para él es como si no estuviera.
fn propio<'a>(documento: &'a Document, de: &'a Dictionary, clave: &[u8]) -> Option<&'a Object> {
    let valor = de.get(clave).ok()?;
    let sirve = match (clave, a_un_paso(documento, valor)) {
        // Los demás visores sí siguen dos referencias: sin ellos la hoja saldría vacía.
        (b"Resources", _) => resolver(documento, valor).as_dict().is_ok(),
        (b"Rotate", &Object::Integer(grados)) => i32::try_from(grados).is_ok(),
        (b"Rotate", &Object::Real(grados)) => i32::try_from(grados as i64).is_ok(),
        (b"MediaBox" | b"CropBox", Object::Array(lados)) => {
            let lados = lados.iter().map(|lado| a_un_paso(documento, lado));
            let mut lados =
                lados.map(|lado| lado.as_reference().is_err() && numero(documento, lado).is_some());
            lados.by_ref().take(4).filter(|&sirve| sirve).count() == 4
        }
        _ => false,
    };
    sirve.then_some(valor)
}

fn es_lo_mismo(documento: &Document, uno: Option<&Object>, otro: Option<&Object>) -> bool {
    let [uno, otro] =
        [uno, otro].map(|valor| valor.map_or(&Object::Null, |v| resolver(documento, v)));
    ptr::eq(uno, otro) || uno == otro
}

fn se_repite_barato(valor: &Object) -> bool {
    match valor {
        Object::Reference(_) | Object::Integer(_) | Object::Real(_) => true,
        Object::Array(lista) => {
            lista.len() <= 4
                && lista
                    .iter()
                    .all(|x| x.as_float().is_ok() || x.as_reference().is_ok())
        }
        _ => false,
    }
}
