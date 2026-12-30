use crate::errores::{DEMASIADO_GRANDE, Resultado};
use std::collections::{HashMap, HashSet};

pub struct Entrada<'a> {
    pub nombre: &'a str,
    pub bytes: &'a [u8],
}

const VERSION: u16 = 20;
const NOMBRES_EN_UTF8: u16 = 0x0800;
// 1980-01-01, la primera fecha que admite el formato: así no sale la hora de la persona.
const FECHA: u16 = (1 << 5) | 1;
const LARGO_LOCAL: u64 = 30;
const LARGO_DE_INDICE: u64 = 46;
const LARGO_DEL_CIERRE: u64 = 22;
const TABLA_CRC: [u32; 256] = tabla_crc();

pub fn empacar(entradas: &[Entrada]) -> Resultado<Vec<u8>> {
    let total = u16::try_from(entradas.len()).map_err(|_| DEMASIADO_GRANDE)?;
    let nombres = nombres_unicos(entradas);
    let mut zip = Vec::with_capacity(largo_final(entradas, &nombres)?);
    let mut indice = Vec::new();
    for (entrada, nombre) in entradas.iter().zip(&nombres) {
        let inicio = zip.len() as u32;
        let ficha = ficha(entrada.bytes, nombre)?;
        zip.extend(0x0403_4B50u32.to_le_bytes());
        zip.extend(&ficha);
        zip.extend(nombre.as_bytes());
        zip.extend(entrada.bytes);
        indice.extend(0x0201_4B50u32.to_le_bytes());
        indice.extend(VERSION.to_le_bytes());
        indice.extend(&ficha);
        // Sin comentario, un solo disco y sin atributos.
        indice.extend([0; 10]);
        indice.extend(inicio.to_le_bytes());
        indice.extend(nombre.as_bytes());
    }
    let inicio_del_indice = zip.len() as u32;
    zip.extend(&indice);
    zip.extend(0x0605_4B50u32.to_le_bytes());
    zip.extend([0; 4]);
    zip.extend(total.to_le_bytes());
    zip.extend(total.to_le_bytes());
    zip.extend((indice.len() as u32).to_le_bytes());
    zip.extend(inicio_del_indice.to_le_bytes());
    zip.extend([0; 2]);
    Ok(zip)
}

/// Se calcula antes de escribir: sin ZIP64, los tamaños y posiciones son de 32 bits.
fn largo_final(entradas: &[Entrada], nombres: &[String]) -> Resultado<usize> {
    let de_archivos: u64 = entradas
        .iter()
        .zip(nombres)
        .map(|(entrada, nombre)| {
            LARGO_LOCAL + LARGO_DE_INDICE + 2 * nombre.len() as u64 + entrada.bytes.len() as u64
        })
        .sum();
    match u32::try_from(de_archivos + LARGO_DEL_CIERRE) {
        Ok(largo) if largo < u32::MAX => Ok(largo as usize),
        _ => Err(DEMASIADO_GRANDE),
    }
}

/// Lo que comparten la cabecera de cada archivo y su renglón en el índice.
fn ficha(bytes: &[u8], nombre: &str) -> Resultado<Vec<u8>> {
    let largo_del_nombre = u16::try_from(nombre.len()).map_err(|_| DEMASIADO_GRANDE)?;
    let tamano = (bytes.len() as u32).to_le_bytes();
    let (sin_comprimir, hora) = (0, 0);
    let mut ficha = Vec::with_capacity(26);
    for campo in [VERSION, NOMBRES_EN_UTF8, sin_comprimir, hora, FECHA] {
        ficha.extend(campo.to_le_bytes());
    }
    ficha.extend(crc32(bytes).to_le_bytes());
    ficha.extend(tamano);
    ficha.extend(tamano);
    ficha.extend(largo_del_nombre.to_le_bytes());
    ficha.extend([0; 2]);
    Ok(ficha)
}

fn nombres_unicos(entradas: &[Entrada]) -> Vec<String> {
    // Sin distinguir mayúsculas: al extraer en Windows o macOS un archivo pisaría al otro.
    let mut usados = HashSet::new();
    let mut siguientes = HashMap::new();
    entradas
        .iter()
        .map(|entrada| {
            let limpio = nombre_limpio(entrada.nombre);
            // Se recuerda por dónde va cada nombre: miles de repetidos no se vuelven cuadráticos.
            let siguiente = siguientes.entry(limpio.to_lowercase()).or_insert(2);
            let mut candidato = limpio.clone();
            while !usados.insert(candidato.to_lowercase()) {
                candidato = numerado(&limpio, *siguiente);
                *siguiente += 1;
            }
            candidato
        })
        .collect()
}

fn nombre_limpio(nombre: &str) -> String {
    let limpio = nombre
        .chars()
        .filter(|&letra| !matches!(letra, '/' | '\\') && !letra.is_control())
        .collect::<String>()
        .replace("..", "");
    if limpio.is_empty() || limpio == "." {
        "archivo".to_string()
    } else {
        limpio
    }
}

fn numerado(nombre: &str, numero: u32) -> String {
    let corte = nombre
        .rfind('.')
        .filter(|&punto| punto > 0)
        .unwrap_or(nombre.len());
    let (base, extension) = nombre.split_at(corte);
    format!("{base} ({numero}){extension}")
}

const fn tabla_crc() -> [u32; 256] {
    let mut tabla = [0; 256];
    let mut indice = 0;
    while indice < 256 {
        let mut valor = indice as u32;
        let mut bit = 0;
        while bit < 8 {
            valor = if valor & 1 == 1 {
                0xEDB8_8320 ^ (valor >> 1)
            } else {
                valor >> 1
            };
            bit += 1;
        }
        tabla[indice] = valor;
        indice += 1;
    }
    tabla
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| {
        TABLA_CRC[usize::from(crc as u8 ^ byte)] ^ (crc >> 8)
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn entrada<'a>(nombre: &'a str, bytes: &'a [u8]) -> Entrada<'a> {
        Entrada { nombre, bytes }
    }

    fn numero(zip: &[u8], en: usize, largo: usize) -> usize {
        zip[en..en + largo]
            .iter()
            .rev()
            .fold(0, |n, &byte| n * 256 + usize::from(byte))
    }

    /// Lee el índice como lo haría un extractor y devuelve cada nombre con su contenido.
    fn leer(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
        let cierre = zip.len() - 22;
        assert_eq!(numero(zip, cierre, 4), 0x0605_4B50);
        let mut renglon = numero(zip, cierre + 16, 4);
        (0..numero(zip, cierre + 10, 2))
            .map(|_| {
                assert_eq!(numero(zip, renglon, 4), 0x0201_4B50);
                let largo_del_nombre = numero(zip, renglon + 28, 2);
                let local = numero(zip, renglon + 42, 4);
                assert_eq!(numero(zip, local, 4), 0x0403_4B50);
                assert_eq!(zip[local + 4..local + 30], zip[renglon + 6..renglon + 32]);
                assert_eq!(numero(zip, local + 6, 2), 0x0800);
                assert_eq!(numero(zip, local + 8, 6), usize::from(FECHA) << 32);
                let tamano = numero(zip, local + 18, 4);
                let datos = local + 30 + largo_del_nombre;
                let contenido = zip[datos..datos + tamano].to_vec();
                assert_eq!(numero(zip, local + 14, 4), crc32(&contenido) as usize);
                let nombre = zip[renglon + 46..renglon + 46 + largo_del_nombre].to_vec();
                renglon += 46 + largo_del_nombre;
                (String::from_utf8(nombre).unwrap(), contenido)
            })
            .collect()
    }

    fn nombres(pedidos: &[&str]) -> Vec<String> {
        let entradas: Vec<Entrada> = pedidos.iter().map(|n| entrada(n, b"")).collect();
        leer(&empacar(&entradas).unwrap())
            .into_iter()
            .map(|(nombre, _)| nombre)
            .collect()
    }

    #[test]
    fn el_crc_es_el_estandar() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn guarda_cada_archivo_tal_cual() {
        let zip = empacar(&[
            entrada("año ñandú.pdf", b"%PDF-uno"),
            entrada("b.png", &[0; 300]),
        ])
        .unwrap();
        assert_eq!(
            leer(&zip),
            [
                ("año ñandú.pdf".to_string(), b"%PDF-uno".to_vec()),
                ("b.png".to_string(), vec![0; 300]),
            ]
        );
        assert_eq!(leer(&empacar(&[]).unwrap()), []);
    }

    #[test]
    fn numera_los_nombres_repetidos() {
        assert_eq!(
            nombres(&[
                "a.pdf",
                "a.pdf",
                "A.PDF",
                "a (2).pdf",
                "a.pdf",
                "sin",
                "sin",
                ".x",
                ".x"
            ]),
            [
                "a.pdf",
                "a (2).pdf",
                "A (3).PDF",
                "a (2) (2).pdf",
                "a (4).pdf",
                "sin",
                "sin (2)",
                ".x",
                ".x (2)"
            ]
        );
    }

    #[test]
    fn los_nombres_no_salen_de_su_carpeta() {
        assert_eq!(
            nombres(&[
                "../../etc/clave",
                "..\\a.pdf",
                ".\u{1}./b",
                "c\nd\u{7f}\u{85}.pdf",
                "a...b",
                "..",
                "/",
                ""
            ]),
            [
                "etcclave",
                "a.pdf",
                "b",
                "cd.pdf",
                "a.b",
                "archivo",
                "archivo (2)",
                "archivo (3)"
            ]
        );
    }

    #[test]
    fn lo_que_no_cabe_se_rechaza_sin_escribirlo() {
        let muchas: Vec<Entrada> = (0..65_536).map(|_| entrada("a", b"")).collect();
        assert_eq!(empacar(&muchas), Err(DEMASIADO_GRANDE));
        assert_eq!(leer(&empacar(&muchas[1..]).unwrap()).len(), 65_535);
        let grande = vec![0; 70_000];
        let pesadas: Vec<Entrada> = (0..65_000).map(|_| entrada("a", &grande)).collect();
        assert_eq!(empacar(&pesadas), Err(DEMASIADO_GRANDE));
        let larguisimo = "a".repeat(65_536);
        assert_eq!(empacar(&[entrada(&larguisimo, b"")]), Err(DEMASIADO_GRANDE));
    }
}
