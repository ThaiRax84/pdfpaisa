use crate::contenido::{categoria_de, operaciones};
use crate::lectura::{hijo, lista, nombre, resolver};
use crate::limpieza::apariencias;
use crate::recorte::entero;
use crate::tablas::nombre_de;
use crate::valor::textos;
use crate::visores::{Clase, Habia, LETRAS, Quienes, Sitio, TODOS, Visores, citados, dibujados};
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::array;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

// Una forma se recorre otra vez por cada quien que la usa: sin tope, un archivo chico pediría horas.
const TOPE_DE_PASOS: usize = 1 << 23;

/// Deja en cada letra Type3 solo los glifos que escriben las `paginas`. Devuelve si alguna se quedó
/// completa porque no se supo cuáles eran.
pub fn recortar(documento: &mut Document, paginas: &[ObjectId], habia: &Habia) -> bool {
    let letras: Vec<ObjectId> = documento
        .objects
        .iter()
        .filter(|(_, objeto)| {
            let letra = objeto.as_dict().ok();
            letra.is_some_and(|letra| nombre(documento, letra, b"Subtype") == Some(b"Type3"))
        })
        .map(|(&id, _)| id)
        .collect();
    let mut recorrido = Recorrido::por(documento, &letras, habia);
    if !letras.is_empty() && recorrido.paginas(paginas).is_none() {
        return true;
    }
    let recortadas: Vec<Option<Dictionary>> = letras
        .iter()
        .map(|letra| recorrido.letras.get(letra)?.recortada())
        .collect();
    let hay_completas = recortadas.iter().any(Option::is_none);
    for (id, recortada) in letras.into_iter().zip(recortadas) {
        if let Some(recortada) = recortada {
            documento.objects.insert(id, recortada.into());
        }
    }
    hay_completas
}

/// Una letra Type3 y lo que se ha escrito con ella.
struct Letra<'a> {
    documento: &'a Document,
    diccionario: &'a Dictionary,
    glifos: Option<&'a Dictionary>,
    /// Los nombres que da su `Differences`.
    diferencias: BTreeMap<u8, &'a [u8]>,
    /// El nombre del glifo de cada código escrito, si se sabe.
    escritos: BTreeMap<u8, Option<&'a [u8]>>,
}

impl<'a> Letra<'a> {
    fn de(documento: &'a Document, diccionario: &'a Dictionary) -> Self {
        let codigos = hijo(documento, diccionario, b"Encoding");
        let cambios = codigos.map_or(&[][..], |de| lista(documento, de, b"Differences"));
        let mut diferencias = BTreeMap::new();
        let mut codigo: i64 = 0;
        for cambio in cambios {
            match resolver(documento, cambio) {
                Object::Name(nombre) => {
                    if let Ok(codigo) = u8::try_from(codigo) {
                        diferencias.insert(codigo, nombre.as_slice());
                    }
                    codigo = codigo.saturating_add(1);
                }
                otro => codigo = otro.as_i64().unwrap_or(codigo),
            }
        }
        Self {
            documento,
            diccionario,
            glifos: hijo(documento, diccionario, b"CharProcs"),
            diferencias,
            escritos: BTreeMap::new(),
        }
    }

    /// Anota un código escrito y devuelve el glifo que dibuja.
    fn escribir(&mut self, codigo: u8) -> Option<ObjectId> {
        let nombre = self.nombre(codigo);
        self.escritos.insert(codigo, nombre);
        self.glifos?.get(nombre?).ok()?.as_reference().ok()
    }

    fn nombre(&self, codigo: u8) -> Option<&'a [u8]> {
        let suyo = self.diferencias.get(&codigo).copied();
        suyo.or_else(|| nombre_de(self.tabla(), codigo))
    }

    /// La tabla que da los nombres que no están en `Differences`.
    fn tabla(&self) -> &'a [u8] {
        let escrita = self.diccionario.get(b"Encoding").ok();
        let escrita = escrita.map(|escrita| resolver(self.documento, escrita));
        let tabla = escrita.and_then(|escrita| match escrita {
            Object::Dictionary(de) => nombre(self.documento, de, b"BaseEncoding"),
            otra => otra.as_name().ok(),
        });
        tabla.unwrap_or(b"StandardEncoding")
    }

    /// La letra con solo lo que se escribió; `None` si de algún código no se sabe qué glifo es.
    fn recortada(&self) -> Option<Dictionary> {
        let nombres = self.escritos.values().copied();
        let nombres: BTreeSet<&[u8]> = nombres.collect::<Option<_>>()?;
        let mut letra = self.diccionario.clone();
        if let Some(glifos) = self.glifos {
            let suyos: Dictionary = nombres
                .into_iter()
                .filter_map(|nombre| Some((nombre.to_vec(), glifos.get(nombre).ok()?.clone())))
                .collect();
            letra.set("CharProcs", suyos);
        }
        if let Some(codigos) = hijo(self.documento, self.diccionario, b"Encoding") {
            let suyas = self.escritos.keys().filter_map(|codigo| {
                let nombre = self.diferencias.get(codigo)?.to_vec();
                Some([Object::from(*codigo), Object::Name(nombre)])
            });
            let mut codigos = codigos.clone();
            codigos.set("Differences", suyas.flatten().collect::<Vec<_>>());
            letra.set("Encoding", codigos);
        }
        Some(letra)
    }
}

/// Lo que un contenido hace con las letras, en orden.
enum Paso {
    Guarda,
    Repone,
    /// Los códigos que escribe con la misma letra.
    Escribe(Vec<u8>),
    Nombra(usize, Vec<u8>),
}

/// La letra puesta según cada visor.
type Puestas = [Option<ObjectId>; 3];

/// Un dibujo que hay que leer, dónde busca cada visor sus recursos y la letra que ya estaba puesta.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Dibujo {
    contenido: ObjectId,
    sitio: Sitio,
    puestas: Puestas,
}

struct Recorrido<'a> {
    documento: &'a Document,
    visores: Visores<'a>,
    letras: HashMap<ObjectId, Letra<'a>>,
    pasos: HashMap<ObjectId, Rc<[Paso]>>,
    vistos: HashSet<Dibujo>,
    pendientes: Vec<Dibujo>,
    dados: usize,
}

impl<'a> Recorrido<'a> {
    fn por(documento: &'a Document, letras: &[ObjectId], habia: &'a Habia) -> Self {
        let letras = letras.iter().filter_map(|&id| {
            let diccionario = documento.get_dictionary(id).ok()?;
            Some((id, Letra::de(documento, diccionario)))
        });
        Self {
            documento,
            visores: Visores::de(documento, habia),
            letras: letras.collect(),
            pasos: HashMap::new(),
            vistos: HashSet::new(),
            pendientes: Vec::new(),
            dados: 0,
        }
    }

    /// `None` si algo no se pudo leer: entonces no se sabe qué se escribe.
    fn paginas(&mut self, paginas: &[ObjectId]) -> Option<()> {
        for &pagina in paginas {
            let sitio = self.visores.hoja(pagina);
            self.hoja(pagina, sitio)?;
        }
        for &pagina in paginas {
            if let Some(sitio) = self.visores.otra_vez(pagina) {
                self.vistos.clear();
                self.hoja(pagina, sitio)?;
            }
        }
        Some(())
    }

    fn hoja(&mut self, pagina: ObjectId, sitio: Sitio) -> Option<()> {
        let puestas = Puestas::default();
        self.pendientes.push(Dibujo {
            contenido: pagina,
            sitio,
            puestas,
        });
        for apariencia in apariencias(self.documento, pagina) {
            self.dibujar(sitio, TODOS, Clase::Apariencia, apariencia, puestas);
        }
        while let Some(dibujo) = self.pendientes.pop() {
            if self.vistos.insert(dibujo) {
                self.leer(dibujo)?;
            }
        }
        Some(())
    }

    fn dibujar(
        &mut self,
        sitio: Sitio,
        quienes: Quienes,
        clase: Clase,
        contenido: ObjectId,
        puestas: Puestas,
    ) {
        if matches!(self.documento.get_object(contenido), Ok(Object::Stream(_))) {
            let sitio = self.visores.dentro(sitio, quienes, clase, Some(contenido));
            self.pendientes.push(Dibujo {
                contenido,
                sitio,
                puestas,
            });
        }
    }

    fn leer(&mut self, dibujo: Dibujo) -> Option<()> {
        let pasos = match self.pasos.get(&dibujo.contenido) {
            Some(pasos) => pasos.clone(),
            None => {
                let pasos: Rc<[Paso]> =
                    pasos_de(&entero(self.documento, dibujo.contenido)?)?.into();
                self.pasos.insert(dibujo.contenido, pasos.clone());
                pasos
            }
        };
        self.dados += pasos.len() + 1;
        if self.dados > TOPE_DE_PASOS {
            return None;
        }
        let mut puestas = dibujo.puestas;
        let mut guardadas = Vec::new();
        for paso in pasos.iter() {
            match paso {
                Paso::Guarda => guardadas.push(puestas),
                Paso::Repone => puestas = guardadas.pop().unwrap_or(puestas),
                Paso::Escribe(codigos) => self.escribir(codigos, puestas, dibujo.sitio),
                Paso::Nombra(categoria, nombre) => {
                    puestas = self.nombrar(*categoria, nombre, &dibujo, puestas);
                }
            }
        }
        Some(())
    }

    fn escribir(&mut self, codigos: &[u8], puestas: Puestas, sitio: Sitio) {
        for (visor, puesta) in puestas.iter().enumerate() {
            let Some(id) = puesta.filter(|_| !puestas[..visor].contains(puesta)) else {
                continue;
            };
            let Some(letra) = self.letras.get_mut(&id) else {
                continue;
            };
            let glifos: Vec<ObjectId> = codigos
                .iter()
                .filter_map(|&codigo| letra.escribir(codigo))
                .collect();
            let quienes = puestas.map(|otra| otra == Some(id));
            let clase = Clase::Letra;
            let sitio = self.visores.dentro(sitio, quienes, clase, Some(id));
            let puestas = quienes.map(|la_tiene| la_tiene.then_some(id));
            for glifo in glifos {
                self.dibujar(sitio, quienes, Clase::Glifo, glifo, puestas);
            }
        }
    }

    /// Sigue lo que un nombre encuentra entre los recursos y devuelve las letras que quedan puestas.
    fn nombrar(
        &mut self,
        categoria: usize,
        nombre: &[u8],
        dibujo: &Dibujo,
        mut puestas: Puestas,
    ) -> Puestas {
        for hallazgo in self.visores.hallar(dibujo.sitio, categoria, nombre) {
            let Some(entrada) = hallazgo.entrada else {
                continue;
            };
            let quienes = hallazgo.quienes;
            let con = |letra: Option<ObjectId>, puestas: Puestas| -> Puestas {
                array::from_fn(|visor| {
                    if quienes[visor] {
                        letra
                    } else {
                        puestas[visor]
                    }
                })
            };
            if categoria == LETRAS {
                if let Ok((letra, _)) = self.documento.dereference(entrada) {
                    puestas = con(letra, puestas);
                }
                continue;
            }
            for (clase, id) in dibujados(self.documento, entrada) {
                match clase {
                    Clase::Letra => puestas = con(Some(id), puestas),
                    // Una trama empieza con lo que tenía quien la usa, no con lo que haya puesto después.
                    Clase::Trama => {
                        self.dibujar(dibujo.sitio, quienes, clase, id, dibujo.puestas);
                    }
                    _ => self.dibujar(dibujo.sitio, quienes, clase, id, puestas),
                }
            }
            let citados = citados(self.documento, categoria, entrada);
            for cita in citados.iter().filter(|cita| cita.categoria == LETRAS) {
                if let Some(sitio) = self.visores.citado(dibujo.sitio, quienes, cita) {
                    let dibujo = Dibujo { sitio, ..*dibujo };
                    puestas = self.nombrar(LETRAS, cita.nombre, &dibujo, puestas);
                }
            }
        }
        puestas
    }
}

/// `None` si alguna operación no se entiende.
fn pasos_de(contenido: &[u8]) -> Option<Vec<Paso>> {
    let mut pasos = Vec::new();
    operaciones(contenido, |operador, escrito| {
        match operador {
            b"q" => pasos.push(Paso::Guarda),
            b"Q" => pasos.push(Paso::Repone),
            b"Tj" | b"TJ" | b"'" | b"\"" => {
                if !matches!(pasos.last(), Some(Paso::Escribe(_))) {
                    pasos.push(Paso::Escribe(Vec::new()));
                }
                let escrita = operacion(escrito)?;
                if let Some(Paso::Escribe(codigos)) = pasos.last_mut() {
                    for codigo in textos(&escrita).flatten() {
                        if !codigos.contains(codigo) {
                            codigos.push(*codigo);
                        }
                    }
                }
            }
            b"Tf" | b"gs" | b"Do" | b"scn" | b"SCN" if escrito.contains(&b'/') => {
                let escrita = operacion(escrito)?;
                let nombre = escrita.operands.iter().find_map(|uno| uno.as_name().ok());
                let nombrado = categoria_de(operador).zip(nombre);
                pasos.extend(nombrado.map(|(una, nombre)| Paso::Nombra(una, nombre.to_vec())));
            }
            _ => {}
        }
        Some(())
    })?;
    Some(pasos)
}

/// Una sola operación con lo que lleva delante.
fn operacion(escrita: &[u8]) -> Option<Operation> {
    Content::decode_strict(escrita).ok()?.operations.pop()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::limpieza::{Antes, limpiar};
    use lopdf::{Stream, dictionary};

    fn flujo(documento: &mut Document, mut de: Dictionary, contenido: &str) -> ObjectId {
        de.set("BBox", vec![0.into(), 0.into(), 9.into(), 9.into()]);
        documento.add_object(Stream::new(de, contenido.as_bytes().to_vec()))
    }

    /// Una letra con un glifo por cada par de código y nombre; su dibujo dice el nombre.
    fn letra(documento: &mut Document, glifos: &[(u8, &str)]) -> ObjectId {
        let dibujos: Dictionary = glifos
            .iter()
            .map(|&(_, nombre)| {
                let dibujo = flujo(documento, Dictionary::new(), &format!("[({nombre})] x"));
                (nombre.as_bytes().to_vec(), dibujo.into())
            })
            .collect();
        let cambios = glifos
            .iter()
            .flat_map(|&(codigo, nombre)| [codigo.into(), Object::Name(nombre.into())]);
        documento.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type3", "CharProcs" => dibujos,
            "Encoding" => dictionary! { "Differences" => cambios.collect::<Vec<_>>() },
        })
    }

    /// Los nombres de glifo que quedan en los dibujos y en los códigos de lo que sale, y si hay dudas.
    fn quedan(
        mut documento: Document,
        contenido: &str,
        recursos: Dictionary,
        anotaciones: Vec<Object>,
    ) -> (String, bool) {
        let contenido = flujo(&mut documento, Dictionary::new(), contenido);
        let hoja = documento.add_object(dictionary! {
            "Type" => "Page", "Contents" => contenido, "Resources" => recursos,
            "Annots" => anotaciones,
        });
        let hechos = limpiar(&mut documento, &[hoja], &Antes::default()).unwrap();
        let mut nombres = BTreeSet::new();
        for objeto in documento.objects.values() {
            if let Ok(flujo) = objeto.as_stream() {
                let escrito = String::from_utf8_lossy(&flujo.content);
                let nombre = escrito
                    .strip_prefix("[(")
                    .and_then(|x| x.strip_suffix(")] x"));
                nombres.extend(nombre.map(str::to_string));
            } else if let Ok(letra) = objeto.as_dict()
                && let Some(codigos) = hijo(&documento, letra, b"Encoding")
            {
                let cambios = lista(&documento, codigos, b"Differences").iter();
                let nombrados = cambios.filter_map(|cambio| cambio.as_name().ok());
                nombres.extend(nombrados.map(|nombre| String::from_utf8_lossy(nombre).into()));
            }
        }
        (nombres.into_iter().collect(), hechos.dudas)
    }

    const TODOS: [(u8, &str); 6] = [
        (65, "A"),
        (66, "B"),
        (67, "C"),
        (68, "D"),
        (69, "E"),
        (90, "Z"),
    ];

    #[test]
    fn de_una_letra_quedan_los_glifos_de_todo_lo_que_se_escribe() {
        let casos = [
            ("/F 9 Tf (A) Tj", "A"),
            ("/F 9 Tf [(A) -9 <42>] TJ (C) ' 1 2 (\\104) \"", "ABCD"),
            ("/F 9 Tf (A) Tj /Otra 9 Tf (Z) Tj", "A"),
            ("q /F 9 Tf (A) Tj Q (Z) Tj", "A"),
            ("/F 9 Tf q /Otra 9 Tf (Z) Tj Q (B) Tj", "B"),
            ("/F 9 Tf % (Z) Tj\n/Z gs", ""),
            ("BI /W 1 /H 1 /BPC 8 /CS /G ID ) EI /F 9 Tf (A) Tj", "A"),
            ("/#46 9 Tf (A) Tj", "A"),
            ("/Fo Do", "B"),
            ("/F 9 Tf /Hereda Do", "C"),
            ("/Pattern cs 1 0 0 /Tr scn", "D"),
            ("/Mas gs", "E"),
            ("/Pone gs (B) Tj", "B"),
            ("/Suya 9 Tf (a) Tj", "A"),
        ];
        for (contenido, esperados) in casos {
            let mut d = Document::with_version("1.7");
            let puesta = letra(&mut d, &TODOS);
            let otra = d.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1" });
            let fuentes = dictionary! { "F" => puesta, "Otra" => otra };
            let con = |clase: &str| {
                dictionary! {
                    clase => 1, "Subtype" => "Form",
                    "Resources" => dictionary! { "Font" => fuentes.clone() },
                }
            };
            let forma = flujo(&mut d, con("FormType"), "/F 9 Tf (B) Tj");
            let hereda = flujo(&mut d, con("FormType"), "(C) Tj");
            let trama = flujo(&mut d, con("PatternType"), "/F 9 Tf (D) Tj");
            let mascara = flujo(&mut d, con("FormType"), "/F 9 Tf (E) Tj");
            // Un glifo que escribe con otra letra Type3, que toma de los recursos de la suya.
            let dentro = flujo(&mut d, Dictionary::new(), "/F 9 Tf (A) Tj");
            let suya = d.add_object(dictionary! {
                "Type" => "Font", "Subtype" => "Type3",
                "CharProcs" => dictionary! { "a" => dentro },
                "Resources" => dictionary! { "Font" => fuentes.clone() },
            });
            let mut fuentes = fuentes;
            fuentes.set("Suya", suya);
            let recursos = dictionary! {
                "Font" => fuentes,
                "XObject" => dictionary! { "Fo" => forma, "Hereda" => hereda },
                "Pattern" => dictionary! { "Tr" => trama },
                "ExtGState" => dictionary! {
                    "Mas" => dictionary! { "SMask" => dictionary! { "G" => mascara } },
                    "Pone" => dictionary! { "Font" => vec![puesta.into(), 9.into()] },
                },
            };
            let hecho = quedan(d, contenido, recursos, Vec::new());
            assert_eq!(hecho, (esperados.to_string(), false), "{contenido}");
        }
    }

    #[test]
    fn no_cuenta_lo_que_parece_escrito_dentro_de_una_imagen() {
        let mut d = Document::with_version("1.7");
        let puesta = letra(&mut d, &TODOS);
        let recursos = dictionary! { "Font" => dictionary! { "F" => puesta } };
        let contenido = "/F 9 Tf BI /W 10 /H 1 /BPC 8 /CS /G ID EI (Z) Tj EI (A) Tj";
        let hecho = quedan(d, contenido, recursos, Vec::new());
        assert_eq!(hecho, ("A".to_string(), true));
    }

    #[test]
    fn tambien_cuenta_lo_que_escriben_las_apariencias() {
        let mut d = Document::with_version("1.7");
        let puesta = letra(&mut d, &TODOS);
        let recursos = dictionary! { "Font" => dictionary! { "F" => puesta } };
        let de = dictionary! { "Subtype" => "Form", "Resources" => recursos.clone() };
        let mut dibujos = ["A", "B", "C"]
            .map(|uno| {
                let dibujo = flujo(&mut d, de.clone(), &format!("/F 9 Tf ({uno}) Tj"));
                Object::from(dibujo)
            })
            .into_iter();
        let mut siguiente = || dibujos.next().unwrap();
        let estados = dictionary! { "Si" => siguiente(), "No" => siguiente() };
        let nota = dictionary! {
            "Subtype" => "Stamp", "AP" => dictionary! { "N" => estados, "D" => siguiente() },
        };
        let hecho = quedan(d, "", recursos, vec![nota.into()]);
        assert_eq!(hecho, ("ABC".to_string(), false));
    }

    #[test]
    fn sin_differences_el_nombre_sale_de_la_tabla() {
        let casos: [(Object, &str, &str); 5] = [
            (Object::Null, "(A) Tj", "A"),
            ("WinAnsiEncoding".into(), "(A1\\361) Tj", "Antildeone"),
            ("MacRomanEncoding".into(), "(\\226) Tj", "ntilde"),
            (
                dictionary! { "BaseEncoding" => "WinAnsiEncoding" }.into(),
                "(\\361) Tj",
                "ntilde",
            ),
            // El signo tiene nombre y la letra no lo trae: no dibuja nada.
            (Object::Null, "( ) Tj", ""),
        ];
        for (codigos, escrito, esperados) in casos {
            let mut d = Document::with_version("1.7");
            let puesta = letra(&mut d, &[(1, "A"), (2, "one"), (3, "ntilde"), (4, "Z")]);
            d.get_dictionary_mut(puesta)
                .unwrap()
                .set("Encoding", codigos);
            let recursos = dictionary! { "Font" => dictionary! { "F" => puesta } };
            let contenido = format!("/F 9 Tf {escrito}");
            let hecho = quedan(d, &contenido, recursos, Vec::new());
            assert_eq!(hecho, (esperados.to_string(), false), "{escrito}");
        }
    }

    #[test]
    fn un_codigo_fuera_de_la_letra_no_estorba_a_los_demas() {
        let mut d = Document::with_version("1.7");
        let puesta = letra(&mut d, &[(1, "A"), (2, "Z")]);
        let [a, z] = ["A", "Z"].map(Object::from);
        let cambios = vec![i64::MAX.into(), z.clone(), z, 65.into(), a];
        d.get_dictionary_mut(puesta)
            .unwrap()
            .set("Encoding", dictionary! { "Differences" => cambios });
        let recursos = dictionary! { "Font" => dictionary! { "F" => puesta } };
        let hecho = quedan(d, "/F 9 Tf (A) Tj", recursos, Vec::new());
        assert_eq!(hecho, ("A".to_string(), false));
    }

    #[test]
    fn si_no_se_sabe_que_se_escribe_la_letra_queda_completa_y_hay_dudas() {
        let sin_leer = |filtro: &str| dictionary! { "Filter" => filtro, "Subtype" => "Form" };
        let casos = [
            ("/F 9 Tf (A\\001) Tj", dictionary! { "Subtype" => "Form" }),
            (
                "/F 9 Tf (A) Tj (sin cerrar",
                dictionary! { "Subtype" => "Form" },
            ),
            ("/F 9 Tf [(A) << ] TJ", dictionary! { "Subtype" => "Form" }),
            ("/F 9 Tf (A) Tj /Fo Do", sin_leer("Raro")),
        ];
        for (contenido, de) in casos {
            let mut d = Document::with_version("1.7");
            let puesta = letra(&mut d, &TODOS);
            let forma = flujo(&mut d, de, "f");
            let recursos = dictionary! {
                "Font" => dictionary! { "F" => puesta }, "XObject" => dictionary! { "Fo" => forma },
            };
            let hecho = quedan(d, contenido, recursos, Vec::new());
            assert_eq!(hecho, ("ABCDEZ".to_string(), true), "{contenido}");
        }
    }
}
