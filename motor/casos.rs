//! PDF de prueba que revisan los dos motores: el que dibuja y el que arma tienen que ver las mismas hojas.

const CATALOGO: &str = "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n";
pub const NO_ES_PDF: i32 = -1;

/// Donde el que dibuja deja lo que leyó de cada PDF de la muestra y el que arma lo compara:
/// `cargo test muestra -- --ignored --test-threads=1`, con la carpeta en `MUESTRA` si no es la de siempre.
pub const LEIDO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/muestra.txt");

/// Corre `leer` con cada PDF, en varios hilos; lo que se cae contesta `None`.
pub fn con_la_muestra<T: Send>(
    leer: impl Fn(&str, &[u8]) -> T + Sync + std::panic::RefUnwindSafe,
) -> Vec<(String, Option<T>)> {
    let carpeta = std::env::var("MUESTRA");
    let suya = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../pdfjs/test/pdfs");
    let carpeta = std::fs::read_dir(carpeta.as_deref().unwrap_or(suya)).unwrap();
    let rutas = carpeta.map(|archivo| archivo.unwrap().path());
    let rutas = rutas.filter(|ruta| ruta.extension().is_some_and(|tipo| tipo == "pdf"));
    let rutas = std::sync::Mutex::new(rutas);
    let hechos = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|hilos| {
        for _ in 0..3 {
            hilos.spawn(|| {
                loop {
                    let Some(ruta) = rutas.lock().unwrap().next() else {
                        break;
                    };
                    let nombre = ruta.file_name().unwrap().to_string_lossy().into_owned();
                    let bytes = std::fs::read(&ruta).unwrap();
                    let leido = std::panic::catch_unwind(|| leer(&nombre, &bytes)).ok();
                    hechos.lock().unwrap().push((nombre, leido));
                }
            });
        }
    });
    let mut hechos = hechos.into_inner().unwrap();
    hechos.sort_by(|uno, otro| uno.0.cmp(&otro.0));
    hechos
}

/// Sin los espacios de los lados: cada motor junta los trozos de un contenido a su modo.
pub fn huella(contenido: &[u8]) -> String {
    let contenido = contenido.trim_ascii();
    let mut suma = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(contenido, &mut suma);
    format!(
        "{}-{:016x}",
        contenido.len(),
        std::hash::Hasher::finish(&suma)
    )
}

pub struct Hoja {
    pub numero: u32,
    pub contenido: &'static str,
    /// Ancho y alto de su `MediaBox`, propio o heredado.
    pub medida: [u32; 2],
    /// Si Chrome o Firefox, que heredan por `/Parent`, la verían de otra manera.
    #[allow(dead_code, reason = "solo da dudas el que arma")]
    pub duda: bool,
}

pub struct Caso {
    pub nombre: &'static str,
    pub pdf: String,
    /// El error si no debe abrir.
    pub hojas: Result<Vec<Hoja>, i32>,
}

/// Agrega a `antes` los objetos con su índice, como lo hace quien guarda cambios en un PDF.
pub fn agregar(antes: &str, objetos: &[&str], libres: &[u32], trailer: &str) -> String {
    let mut pdf = antes.to_string();
    let mut indice = String::from("xref\n0 1\n0000000000 65535 f \n");
    for objeto in objetos {
        let numero = objeto.split(' ').next().unwrap();
        indice += &format!("{numero} 1\n{:010} 00000 n \n", pdf.len());
        pdf += objeto;
    }
    for libre in libres {
        indice += &format!("{libre} 1\n0000000000 00001 f \n");
    }
    let anterior = antes
        .rfind("xref\n0 1")
        .map(|lugar| format!("/Prev {lugar}"));
    let inicio = pdf.len();
    let anterior = anterior.unwrap_or_default();
    pdf + &indice
        + &format!(
            "trailer\n<< /Size 20 /Root 1 0 R {anterior} {trailer} >>\nstartxref\n{inicio}\n%%EOF\n"
        )
}

pub fn escribir(objetos: &[&str]) -> String {
    agregar("%PDF-1.4\n", objetos, &[], "")
}

fn objeto(numero: u32, de: &str) -> String {
    format!("{numero} 0 obj\n<< {de} >>\nendobj\n")
}

fn contenido(numero: u32, dice: &str) -> String {
    let largo = dice.len();
    format!("{numero} 0 obj\n<< /Length {largo} >>\nstream\n{dice}\nendstream\nendobj\n")
}

/// La raíz es el 2, con hojas de 100 por 200; las hojas son el 3 y el 4, y dicen «tres» y «cuatro».
fn con(hijos: &str, tres: &str, cuatro: &str, demas: &[&str]) -> String {
    let raiz = format!("/Type /Pages /Count 2 /Kids [{hijos}] /MediaBox [0 0 100 200]");
    let suyos = [
        objeto(2, &raiz),
        objeto(3, &format!("{tres} /Contents 13 0 R")),
        objeto(4, &format!("{cuatro} /Contents 14 0 R")),
        contenido(13, "(tres) Tj"),
        contenido(14, "(cuatro) Tj"),
    ];
    let suyos = suyos.iter().map(String::as_str);
    let todos: Vec<&str> = [CATALOGO]
        .into_iter()
        .chain(suyos)
        .chain(demas.iter().copied())
        .collect();
    escribir(&todos)
}

fn hoja(numero: u32, contenido: &'static str) -> Hoja {
    Hoja {
        numero,
        contenido,
        medida: [100, 200],
        duda: false,
    }
}

fn tres() -> Hoja {
    hoja(3, "(tres) Tj")
}

fn cuatro() -> Hoja {
    hoja(4, "(cuatro) Tj")
}

const HOJA: &str = "/Type /Page /Parent 2 0 R";
const LAS_DOS: &str = "3 0 R 4 0 R";

pub fn casos() -> Vec<Caso> {
    let caso = |nombre, pdf, hojas| Caso { nombre, pdf, hojas };
    let nodo = |numero, de: &str| objeto(numero, &format!("/Type /Pages /Count 1 {de}"));
    let ancha = "/MediaBox [0 0 300 200]";
    vec![
        caso(
            "sana",
            con(LAS_DOS, HOJA, HOJA, &[]),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "falta una hoja",
            con("9 0 R 3 0 R null 7 4 0 R", HOJA, HOJA, &[]),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "repetida",
            con("3 0 R 3 0 R 4 0 R 3 0 R", HOJA, HOJA, &[]),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "sin tipo y con otro tipo",
            con(LAS_DOS, "/Parent 2 0 R", "/Type /Pagina /Parent 2 0 R", &[]),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "una nota entre las hojas",
            con(
                "5 0 R 3 0 R 4 0 R",
                HOJA,
                HOJA,
                &[&objeto(5, "/Subtype /Text /Contents (nota)")],
            ),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "una hoja que también trae Subtype",
            con(LAS_DOS, HOJA, &format!("{HOJA} /Subtype /X"), &[]),
            Ok(vec![tres(), cuatro()]),
        ),
        caso(
            "sin árbol",
            con(
                LAS_DOS,
                &format!("{HOJA} {ancha}"),
                &format!("{HOJA} {ancha}"),
                &[&objeto(5, "/Subtype /Text /Contents (nota)")],
            )
            .replace("/Pages 2 0 R", "/Pages 9 0 R"),
            Ok(vec![
                Hoja {
                    medida: [300, 200],
                    ..tres()
                },
                Hoja {
                    medida: [300, 200],
                    ..cuatro()
                },
            ]),
        ),
        caso(
            "escrita dentro de la lista",
            con("<< /Type /Page /Contents 13 0 R >> 4 0 R", HOJA, HOJA, &[]),
            Err(NO_ES_PDF),
        ),
        caso(
            "con hijas",
            con(LAS_DOS, &format!("{HOJA} /Kids [4 0 R]"), HOJA, &[]),
            Err(NO_ES_PDF),
        ),
        caso(
            "cambió en otra versión guardada",
            agregar(
                &con(LAS_DOS, HOJA, HOJA, &[]),
                &[
                    &objeto(4, &format!("{HOJA} /Contents 15 0 R")),
                    &contenido(13, "(tres otra vez) Tj"),
                    &contenido(15, "(cuatro nueva) Tj"),
                ],
                &[],
                "",
            ),
            Ok(vec![
                hoja(3, "(tres otra vez) Tj"),
                hoja(4, "(cuatro nueva) Tj"),
            ]),
        ),
        caso(
            "se quitó y se movió en otra versión guardada",
            agregar(
                &con(LAS_DOS, HOJA, HOJA, &[]),
                &[
                    &nodo(2, &format!("/Kids [4 0 R 5 0 R] {ancha}")),
                    &objeto(5, &format!("{HOJA} /Contents 13 0 R")),
                ],
                &[3],
                "",
            ),
            Ok(vec![
                Hoja {
                    medida: [300, 200],
                    ..cuatro()
                },
                Hoja {
                    medida: [300, 200],
                    ..hoja(5, "(tres) Tj")
                },
            ]),
        ),
        caso(
            "su padre no es el nodo que la lista",
            con(
                "6 0 R 4 0 R",
                HOJA,
                HOJA,
                &[&nodo(6, &format!("/Parent 2 0 R /Kids [3 0 R] {ancha}"))],
            ),
            Ok(vec![
                Hoja {
                    medida: [300, 200],
                    duda: true,
                    ..tres()
                },
                cuatro(),
            ]),
        ),
        caso(
            "sin padre",
            con(LAS_DOS, "/Type /Page", HOJA, &[]),
            Ok(vec![
                Hoja {
                    duda: true,
                    ..tres()
                },
                cuatro(),
            ]),
        ),
        caso(
            "por dos caminos",
            con(
                "6 0 R 3 0 R 4 0 R",
                "/Type /Page /Parent 6 0 R",
                HOJA,
                &[&nodo(
                    6,
                    &format!("/Parent 2 0 R /Kids [3 0 R 2 0 R 6 0 R] {ancha}"),
                )],
            ),
            Ok(vec![
                Hoja {
                    medida: [300, 200],
                    ..tres()
                },
                cuatro(),
            ]),
        ),
        caso(
            "un nodo escrito dentro de la lista",
            con(
                "<< /Type /Pages /Kids [3 0 R] /MediaBox [0 0 300 200] >> 4 0 R",
                HOJA,
                HOJA,
                &[],
            ),
            Ok(vec![
                Hoja {
                    medida: [300, 200],
                    duda: true,
                    ..tres()
                },
                cuatro(),
            ]),
        ),
        caso(
            "una medida que no es medida",
            con(
                "6 0 R 4 0 R",
                "/Type /Page /Parent 6 0 R",
                &format!("{HOJA} /MediaBox [0 0 (x) 9]"),
                &[&nodo(6, "/Parent 2 0 R /Kids [3 0 R] /MediaBox 7")],
            ),
            Ok(vec![
                Hoja {
                    duda: true,
                    ..tres()
                },
                Hoja {
                    duda: true,
                    ..cuatro()
                },
            ]),
        ),
    ]
}
