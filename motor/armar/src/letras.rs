use crate::lectura::{completo, diccionario, hijo, lista, nombre, resolver};
use crate::limpieza::{apariencias, se_dibuja};
use crate::palabras::{Trozos, es_operador};
use crate::tablas::nombre_de;
use crate::valor::textos;
use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

// Una forma sin recursos se lee otra vez por cada quien que se los presta: sin tope, un archivo
// chico pediría horas.
const TOPE_LEIDO: usize = 256 << 20;

/// Deja en cada letra Type3 solo los glifos que escriben las `paginas`. Devuelve si alguna se quedó
/// completa porque no se supo cuáles eran.
pub fn recortar(documento: &mut Document, paginas: &[ObjectId]) -> bool {
    let letras: Vec<ObjectId> = documento
        .objects
        .iter()
        .filter(|(_, objeto)| {
            let letra = objeto.as_dict().ok();
            letra.is_some_and(|letra| nombre(documento, letra, b"Subtype") == Some(b"Type3"))
        })
        .map(|(&id, _)| id)
        .collect();
    let mut recorrido = Recorrido::por(documento, &letras);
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

/// Un dibujo que hay que leer y lo que recibe de quien lo pone: los recursos si no trae los suyos, y
/// la letra que estaba puesta.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Dibujo {
    contenidos: Vec<ObjectId>,
    recursos: ObjectId,
    letra: Option<ObjectId>,
}

struct Recorrido<'a> {
    documento: &'a Document,
    letras: HashMap<ObjectId, Letra<'a>>,
    /// Los códigos ya escritos con cada letra y quién les prestó recursos.
    escritos: HashSet<(ObjectId, ObjectId, u8)>,
    vistos: HashSet<Dibujo>,
    pendientes: Vec<Dibujo>,
    leido: usize,
}

impl<'a> Recorrido<'a> {
    fn por(documento: &'a Document, letras: &[ObjectId]) -> Self {
        let letras = letras.iter().filter_map(|&id| {
            let diccionario = documento.get_dictionary(id).ok()?;
            Some((id, Letra::de(documento, diccionario)))
        });
        Self {
            documento,
            letras: letras.collect(),
            escritos: HashSet::new(),
            vistos: HashSet::new(),
            pendientes: Vec::new(),
            leido: 0,
        }
    }

    /// `None` si algo no se pudo leer: entonces no se sabe qué se escribe.
    fn paginas(&mut self, paginas: &[ObjectId]) -> Option<()> {
        for &pagina in paginas {
            self.pendientes.push(Dibujo {
                contenidos: self.documento.get_page_contents(pagina),
                recursos: pagina,
                letra: None,
            });
            for apariencia in apariencias(self.documento, pagina) {
                self.dibujar(apariencia, pagina, None);
            }
        }
        while let Some(dibujo) = self.pendientes.pop() {
            if self.vistos.insert(dibujo.clone()) {
                self.leer(&dibujo)?;
            }
        }
        Some(())
    }

    fn dibujar(&mut self, contenido: ObjectId, prestados: ObjectId, letra: Option<ObjectId>) {
        let Ok(Object::Stream(flujo)) = self.documento.get_object(contenido) else {
            return;
        };
        let trae_los_suyos = flujo.dict.has(b"Resources");
        self.pendientes.push(Dibujo {
            contenidos: vec![contenido],
            recursos: if trae_los_suyos { contenido } else { prestados },
            letra,
        });
    }

    fn leer(&mut self, dibujo: &Dibujo) -> Option<()> {
        let mut contenido = Vec::new();
        for &parte in &dibujo.contenidos {
            if let Ok(Object::Stream(flujo)) = self.documento.get_object(parte) {
                contenido.extend_from_slice(&completo(self.documento, flujo)?);
                contenido.push(b'\n');
            }
        }
        self.leido = self.leido.checked_add(contenido.len())?;
        if self.leido > TOPE_LEIDO {
            return None;
        }
        let mut letra = dibujo.letra;
        let mut guardadas = Vec::new();
        let mut desde = 0;
        let mut trozos = Trozos::de(&contenido);
        while let Some(trozo) = trozos.next() {
            let palabra = &contenido[trozo.clone()];
            if !es_operador(palabra) {
                continue;
            }
            let escrito = &contenido[desde..trozo.end];
            desde = trozo.end;
            match palabra {
                // Lo que sigue no lleva delante los datos de la imagen.
                b"ID" => desde = trozos.cierre.as_ref()?.sigue,
                b"q" => guardadas.push(letra),
                b"Q" => letra = guardadas.pop().unwrap_or(letra),
                b"Tj" | b"TJ" | b"'" | b"\"" => {
                    if let Some(letra) = letra {
                        self.escribir(letra, &operacion(escrito)?, dibujo.recursos);
                    }
                }
                b"Tf" | b"gs" | b"Do" | b"scn" | b"SCN" if escrito.contains(&b'/') => {
                    letra = self.nombrar(&operacion(escrito)?, dibujo, letra);
                }
                _ => {}
            }
        }
        (!trozos.a_medias).then_some(())
    }

    fn escribir(&mut self, id: ObjectId, operacion: &Operation, prestados: ObjectId) {
        let Some(letra) = self.letras.get_mut(&id) else {
            return;
        };
        let trae_los_suyos = letra.diccionario.has(b"Resources");
        let recursos = if trae_los_suyos { id } else { prestados };
        let glifos: Vec<ObjectId> = textos(operacion)
            .flatten()
            .filter(|&&codigo| self.escritos.insert((id, recursos, codigo)))
            .flat_map(|&codigo| letra.escribir(codigo))
            .collect();
        for glifo in glifos {
            self.dibujar(glifo, recursos, Some(id));
        }
    }

    /// Sigue lo que una operación nombra entre los recursos y devuelve la letra que queda puesta.
    fn nombrar(
        &mut self,
        operacion: &Operation,
        dibujo: &Dibujo,
        letra: Option<ObjectId>,
    ) -> Option<ObjectId> {
        let categoria: &[u8] = match operacion.operator.as_str() {
            "Tf" => b"Font",
            "gs" => b"ExtGState",
            "Do" => b"XObject",
            _ => b"Pattern",
        };
        let mut nombres = operacion
            .operands
            .iter()
            .filter_map(|uno| uno.as_name().ok());
        let entrada = nombres
            .next()
            .and_then(|nombrado| self.recurso(dibujo.recursos, categoria, nombrado))
            .and_then(|entrada| self.documento.dereference(entrada).ok());
        match entrada {
            Some((id, _)) if categoria == b"Font" => return id,
            Some((Some(id), Object::Stream(flujo))) if se_dibuja(self.documento, flujo) => {
                // Una trama empieza con lo que tenía quien la usa, no con lo que haya puesto después.
                let de_trama = categoria == b"Pattern";
                self.dibujar(
                    id,
                    dibujo.recursos,
                    if de_trama { dibujo.letra } else { letra },
                );
            }
            Some((_, Object::Dictionary(estado))) => {
                return self.estado(estado, dibujo.recursos, letra);
            }
            _ => {}
        }
        letra
    }

    fn recurso(&self, dueno: ObjectId, categoria: &[u8], nombrado: &[u8]) -> Option<&'a Object> {
        let dueno = diccionario(self.documento.objects.get(&dueno)?)?;
        let recursos = hijo(self.documento, dueno, b"Resources")?;
        hijo(self.documento, recursos, categoria)?
            .get(nombrado)
            .ok()
    }

    /// Un estado gráfico, o una trama que trae uno, puede poner una letra y dibujar una máscara.
    fn estado(
        &mut self,
        estado: &'a Dictionary,
        prestados: ObjectId,
        letra: Option<ObjectId>,
    ) -> Option<ObjectId> {
        let estado = hijo(self.documento, estado, b"ExtGState").unwrap_or(estado);
        let mascara = hijo(self.documento, estado, b"SMask");
        let grupo = mascara.and_then(|mascara| mascara.get(b"G").ok()?.as_reference().ok());
        if let Some(grupo) = grupo {
            self.dibujar(grupo, prestados, letra);
        }
        let puesta = lista(self.documento, estado, b"Font").first();
        let puesta = puesta.and_then(|puesta| self.documento.dereference(puesta).ok());
        puesta.map_or(letra, |(id, _)| id)
    }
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
