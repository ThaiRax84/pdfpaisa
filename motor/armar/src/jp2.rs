use crate::lectura::par;
use crate::palabras::en_blanco;
use std::collections::HashMap;

// Una caja: su largo en cuatro bytes, su tipo en otros cuatro y, si el largo es 1, el de verdad en
// los ocho que siguen.
const TIPO: usize = 4;
const CORTA: usize = 8;
const LARGA: usize = 16;
const FIRMA: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n";
// Qué clase de archivo es, escrito de nuevo: la original puede traer lo que sea en su lista.
const CLASE: &[u8] = b"\0\0\0\x14ftypjp2 \0\0\0\0jp2 ";
// Lo que abre una imagen que viene sola, sin cajas.
const SIN_CAJAS: &[u8] = b"\xff\x4f\xff\x51";
// Dice en qué parte del archivo, o en qué otro, están los pedazos de la imagen.
const CON_LUGARES: &[u8] = b"ftbl";

// Las marcas de la imagen comprimida.
const INICIO: u16 = 0xFF4F;
const FUNCIONES: u16 = 0xFF50;
const MEDIDAS: u16 = 0xFF51;
const CODIGO: u16 = 0xFF52;
const CODIGO_DE_UNO: u16 = 0xFF53;
const INDICE: u16 = 0xFF55;
const PERFIL: u16 = 0xFF56;
const INDICE_DE_PAQUETES: u16 = 0xFF57;
const PAQUETES_DE_LA_PARTE: u16 = 0xFF58;
const PERFIL_DE_PARTE_15: u16 = 0xFF59;
const PASOS: u16 = 0xFF5C;
const PASOS_DE_UNO: u16 = 0xFF5D;
const REGION: u16 = 0xFF5E;
const ORDEN: u16 = 0xFF5F;
const ENCABEZADOS: u16 = 0xFF60;
const ENCABEZADOS_DE_LA_PARTE: u16 = 0xFF61;
const REGISTRO: u16 = 0xFF63;
const COMENTARIO: u16 = 0xFF64;
const PARTE: u16 = 0xFF90;
const DATOS: u16 = 0xFF93;
const FIN: u16 = 0xFFD9;

/// El JPEG 2000 con solo lo que hace falta para verlo: su cabecera y la imagen comprimida, sin
/// comentarios. `None` si no se entiende.
pub fn jp2_sin_datos(jp2: &[u8]) -> Option<Vec<u8>> {
    if jp2.starts_with(SIN_CAJAS) {
        return imagen_limpia(jp2);
    }
    let (mut cabecera, mut imagen) = (None, None);
    for (tipo, datos) in cajas(jp2.strip_prefix(FIRMA)?)? {
        // Con dos no se sabe cuál muestra cada visor.
        match tipo {
            b"jp2h" if cabecera.is_none() => cabecera = Some(cabecera_limpia(datos)?),
            b"jp2c" if imagen.is_none() => imagen = Some(imagen_limpia(datos)?),
            b"jp2h" | b"jp2c" | CON_LUGARES => return None,
            // Las demás traen ubicación, autor o textos, o lo que solo usa quien junta varias.
            _ => {}
        }
    }
    let partes = [
        FIRMA,
        CLASE,
        &caja(b"jp2h", &cabecera?)?,
        &caja(b"jp2c", &imagen?)?,
    ];
    Some(partes.concat())
}

/// El tipo y los datos de cada caja.
fn cajas(datos: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut cajas = Vec::new();
    let mut resto = datos;
    while !en_blanco(resto) {
        let (cabeza, largo) = medida(resto)?;
        let (caja, cola) = resto.split_at_checked(largo)?;
        cajas.push((&caja[TIPO..CORTA], &caja[cabeza..]));
        resto = cola;
    }
    Some(cajas)
}

/// Lo que mide el encabezado de la primera caja y lo que mide toda.
fn medida(datos: &[u8]) -> Option<(usize, usize)> {
    let escrito = u32::from_be_bytes(*datos.first_chunk()?);
    datos.get(TIPO..CORTA)?;
    match usize::try_from(escrito).ok()? {
        // La última puede decir que llega hasta el final.
        0 => Some((CORTA, datos.len())),
        1 => {
            let largo = u64::from_be_bytes(*datos.get(CORTA..)?.first_chunk()?);
            let largo = usize::try_from(largo).ok()?;
            (largo >= LARGA).then_some((LARGA, largo))
        }
        largo => (largo >= CORTA).then_some((CORTA, largo)),
    }
}

fn caja(tipo: &[u8], datos: &[u8]) -> Option<Vec<u8>> {
    let largo = u32::try_from(datos.len() + CORTA).ok()?;
    Some([&largo.to_be_bytes(), tipo, datos].concat())
}

/// Las medidas y los colores. Cada caja dice cuánto debe medir: si trae de más, no se entiende.
fn cabecera_limpia(datos: &[u8]) -> Option<Vec<u8>> {
    let mut limpia: Vec<u8> = Vec::new();
    let mut vistas: Vec<&[u8]> = Vec::new();
    let mut componentes = 0;
    for (tipo, datos) in cajas(datos)? {
        let cuadra = match tipo {
            b"ihdr" => {
                componentes = en_dos(datos, 8)?;
                datos.len() == 14
            }
            b"bpcc" => datos.len() == componentes,
            b"pclr" => datos.len() == largo_de_paleta(datos)?,
            b"cmap" => datos.len().is_multiple_of(4),
            b"cdef" => datos.len() == 2 + 6 * en_dos(datos, 0)?,
            b"colr" => {
                if let Some(color) = color_limpio(datos)? {
                    limpia.extend(caja(tipo, color)?);
                    vistas.push(tipo);
                }
                continue;
            }
            _ => continue,
        };
        (cuadra && !vistas.contains(&tipo)).then_some(())?;
        limpia.extend(caja(tipo, datos)?);
        vistas.push(tipo);
    }
    let completa = vistas.first() == Some(&&b"ihdr"[..]) && vistas.contains(&&b"colr"[..]);
    completa.then_some(limpia)
}

/// Cuántos colores hay, cuántas columnas y los bits de cada una; siguen los colores.
fn largo_de_paleta(datos: &[u8]) -> Option<usize> {
    let columnas = usize::from(*datos.get(2)?);
    let bits = datos.get(3..3 + columnas)?;
    let de_cada_color = bits.iter().map(|bits| usize::from(bits & 0x7F) / 8 + 1);
    Some(3 + columnas + en_dos(datos, 0)? * de_cada_color.sum::<usize>())
}

/// Un espacio por su número o un perfil de color. `Some(None)` si es de otra clase, que solo entiende
/// quien la hizo.
fn color_limpio(datos: &[u8]) -> Option<Option<&[u8]>> {
    const ANTES: usize = 3;
    const LAB: usize = 14;
    let cuerpo = datos.get(ANTES..)?;
    let largo = match datos[0] {
        // El espacio Lab lleva además siete números, que pueden faltar.
        1 if en_cuatro(cuerpo, 0)? == LAB && cuerpo.len() >= 32 => 32,
        1 => 4,
        2 | 3 => {
            // Un perfil dice al principio cuánto mide.
            (cuerpo.get(36..40)? == b"acsp").then_some(())?;
            en_cuatro(cuerpo, 0)?
        }
        _ => return Some(None),
    };
    Some(Some(datos.get(..ANTES + largo)?))
}

/// Una marca de la imagen comprimida con lo que dice, sin contar su largo.
struct Segmento<'a> {
    marca: u16,
    datos: &'a [u8],
}

impl<'a> Segmento<'a> {
    /// El que está al principio de `datos` y lo que sigue.
    fn primero(datos: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let largo = en_dos(datos, 2)?.checked_add(2)?;
        let (suyo, cola) = datos.split_at_checked(largo)?;
        let datos = suyo.get(4..)?;
        let marca = u16::from_be_bytes(*suyo.first_chunk()?);
        Some((Self { marca, datos }, cola))
    }

    fn escribir(&self, limpia: &mut Vec<u8>) {
        let largo = self.datos.len() as u16 + 2;
        limpia.extend(self.marca.to_be_bytes());
        limpia.extend(largo.to_be_bytes());
        limpia.extend(self.datos);
    }
}

/// Lo que dice la cabecera de la imagen y hace falta para saber si lo demás cuadra.
#[derive(Default)]
struct Medidas {
    componentes: usize,
    pedazos: usize,
    /// El mayor número de niveles de los que se han dicho.
    niveles: usize,
    /// El mayor número de pasos de cuantización.
    pasos: usize,
}

impl Medidas {
    fn de(datos: &[u8]) -> Option<Self> {
        let en = |lugar| en_cuatro(datos, lugar);
        let componentes = en_dos(datos, 34)?;
        (datos.len() == 36 + 3 * componentes).then_some(())?;
        let a_lo = |fin: usize, inicio: usize, lado: usize| {
            Some(
                fin.checked_sub(inicio)?
                    .div_ceil(Some(lado).filter(|&lado| lado > 0)?),
            )
        };
        let pedazos =
            a_lo(en(2)?, en(26)?, en(18)?)?.checked_mul(a_lo(en(6)?, en(30)?, en(22)?)?)?;
        Some(Self {
            componentes,
            pedazos,
            ..Self::default()
        })
    }

    /// Si un segmento hace falta para ver la imagen; `None` si no se conoce o no mide lo que debe.
    fn se_queda(&mut self, segmento: &Segmento) -> Option<bool> {
        let datos = segmento.datos;
        // El número de un componente ocupa dos bytes si son muchos.
        let de_uno = if self.componentes < 257 { 1 } else { 2 };
        let cuadra = match segmento.marca {
            CODIGO => self.mide_el_codigo(datos.first()?, datos.get(5..)?),
            CODIGO_DE_UNO => self.mide_el_codigo(datos.get(de_uno)?, datos.get(de_uno + 1..)?),
            PASOS => self.miden_los_pasos(datos),
            PASOS_DE_UNO => self.miden_los_pasos(datos.get(de_uno..)?),
            REGION => datos.len() == de_uno + 2,
            ORDEN => {
                let mut cambios = datos.chunks(5 + 2 * de_uno);
                // Cada uno acaba con cuál de los cinco órdenes sigue.
                cambios.all(|uno| uno.len() == 5 + 2 * de_uno && uno.last() <= Some(&4))
            }
            FUNCIONES => datos.len() == 4 + 2 * en_cuatro(datos, 0)?.count_ones() as usize,
            ENCABEZADOS | ENCABEZADOS_DE_LA_PARTE => true,
            INDICE | PERFIL | INDICE_DE_PAQUETES | PAQUETES_DE_LA_PARTE | PERFIL_DE_PARTE_15
            | REGISTRO | COMENTARIO => return Some(false),
            _ => return None,
        };
        cuadra.then_some(true)
    }

    /// Niveles, bloques, estilo y filtro y, si `estilo` lo dice, un byte más por cada nivel.
    fn mide_el_codigo(&mut self, estilo: &u8, datos: &[u8]) -> bool {
        let niveles = usize::from(datos.first().copied().unwrap_or(u8::MAX));
        self.niveles = self.niveles.max(niveles);
        let de_mas = if estilo & 1 == 1 { niveles + 1 } else { 0 };
        niveles <= 32 && datos.len() == 5 + de_mas
    }

    fn miden_los_pasos(&mut self, datos: &[u8]) -> bool {
        let Some((estilo, pasos)) = datos.split_first() else {
            return false;
        };
        let (cuantos, cuadra) = match estilo & 0x1F {
            0 => (pasos.len(), true),
            1 => (1, pasos.len() == 2),
            2 => (pasos.len() / 2, pasos.len().is_multiple_of(2)),
            _ => (0, false),
        };
        self.pasos = self.pasos.max(cuantos);
        cuadra
    }

    /// Uno por cada banda: tres de cada nivel y la que queda. Los que sobran no los usa nadie.
    fn cuadran_los_pasos(&self) -> bool {
        self.pasos <= 3 * self.niveles + 1
    }
}

fn imagen_limpia(datos: &[u8]) -> Option<Vec<u8>> {
    let mut limpia = Vec::with_capacity(datos.len());
    limpia.extend(INICIO.to_be_bytes());
    let (primero, mut resto) = Segmento::primero(datos.strip_prefix(&INICIO.to_be_bytes())?)?;
    (primero.marca == MEDIDAS).then_some(())?;
    let mut medidas = Medidas::de(primero.datos)?;
    primero.escribir(&mut limpia);
    while en_dos(resto, 0)? != usize::from(PARTE) {
        let (segmento, cola) = Segmento::primero(resto)?;
        if medidas.se_queda(&segmento)? {
            segmento.escribir(&mut limpia);
        }
        resto = cola;
    }
    let mut partes = HashMap::new();
    while resto.starts_with(&PARTE.to_be_bytes()) {
        resto = parte_limpia(resto, &mut medidas, &mut partes, &mut limpia)?;
    }
    medidas.cuadran_los_pasos().then_some(())?;
    // Sin su marca de final los visores la muestran igual; lo que venga después no es de la imagen.
    if resto.starts_with(&FIN.to_be_bytes()) {
        limpia.extend(FIN.to_be_bytes());
    } else {
        en_blanco(resto).then_some(())?;
    }
    Some(limpia)
}

/// Copia la parte con la que empieza `datos` y entrega lo que sigue. `partes` lleva la cuenta de las
/// que ya salieron de cada pedazo de la imagen.
fn parte_limpia<'a>(
    datos: &'a [u8],
    medidas: &mut Medidas,
    partes: &mut HashMap<usize, u8>,
    limpia: &mut Vec<u8>,
) -> Option<&'a [u8]> {
    const DE_LA_PARTE: usize = 12;
    const SU_LARGO: usize = 6;
    let (parte, mut resto) = Segmento::primero(datos)?;
    let &[p1, p2, _, _, _, _, numero, _] = parte.datos else {
        return None;
    };
    let pedazo = usize::from(u16::from_be_bytes([p1, p2]));
    let van = partes.entry(pedazo).or_default();
    (pedazo < medidas.pedazos && numero == *van).then_some(())?;
    *van = van.checked_add(1)?;

    let inicio = limpia.len();
    limpia.extend_from_slice(&datos[..DE_LA_PARTE]);
    while en_dos(resto, 0)? != usize::from(DATOS) {
        let (segmento, cola) = Segmento::primero(resto)?;
        if medidas.se_queda(&segmento)? {
            segmento.escribir(limpia);
        }
        resto = cola;
    }
    let cabeza = datos.len() - resto.len();
    let quitados = cabeza - (limpia.len() - inicio);
    let dicho = en_cuatro(datos, SU_LARGO)?;
    // Entre los datos nunca aparece la marca del final. Sin un largo que sirva, porque dice que llega
    // hasta el final o porque la imagen está cortada, acaban en ella o donde se acabe todo.
    let hasta = Some(dicho).filter(|dicho| (cabeza..=datos.len()).contains(dicho));
    let es_el_final = |a, b| (a == FIN.to_be_bytes()[0]) & (b == FIN.to_be_bytes()[1]);
    let marca = par(&datos[..hasta.unwrap_or(datos.len())], cabeza, es_el_final);
    let fin = match (hasta, marca) {
        (Some(_), Some(_)) => return None,
        (Some(fin), None) | (None, Some(fin)) => fin,
        (None, None) => datos.len(),
    };
    limpia.extend_from_slice(&datos[cabeza..fin]);
    if dicho > 0 {
        let largo = u32::try_from(dicho.checked_sub(quitados)?).ok()?;
        limpia[inicio + SU_LARGO..][..4].copy_from_slice(&largo.to_be_bytes());
    }
    Some(&datos[fin..])
}

fn en_dos(datos: &[u8], lugar: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        *datos.get(lugar..)?.first_chunk()?,
    )))
}

fn en_cuatro(datos: &[u8], lugar: usize) -> Option<usize> {
    usize::try_from(u32::from_be_bytes(*datos.get(lugar..)?.first_chunk()?)).ok()
}

#[cfg(test)]
pub mod pruebas {
    use super::*;
    use crate::lectura::contiene;

    const SECRETO: &[u8] = b"SECRETO";
    const COLOR: &[u8] = &[1, 0, 0, 0, 0, 0, 17];

    fn segmento(marca: u16, datos: &[u8]) -> Vec<u8> {
        let mut escrito = Vec::new();
        Segmento { marca, datos }.escribir(&mut escrito);
        escrito
    }

    /// De un color y de `pedazos` pedazos de un punto, uno junto a otro.
    fn medidas(pedazos: u8) -> Vec<u8> {
        let mut datos = [0; 39];
        datos[5] = pedazos;
        datos[35] = 1;
        for lugar in [9, 21, 25, 37, 38] {
            datos[lugar] = 1;
        }
        datos[36] = 7;
        segmento(MEDIDAS, &datos)
    }

    fn codigo(niveles: u8) -> Vec<u8> {
        segmento(CODIGO, &[0, 0, 0, 1, 0, niveles, 4, 4, 0, 1])
    }

    fn pasos(cuantos: usize) -> Vec<u8> {
        segmento(PASOS, &[&[0x40], vec![8; cuantos].as_slice()].concat())
    }

    /// El pedazo, el número de la parte, lo que va antes de los datos y los datos.
    fn parte(pedazo: u8, numero: u8, antes: &[u8], datos: &[u8]) -> Vec<u8> {
        let cuerpo = [antes, &DATOS.to_be_bytes(), datos].concat();
        let largo = (cuerpo.len() as u32 + 12).to_be_bytes();
        let [l1, l2, l3, l4] = largo;
        let cabeza = segmento(PARTE, &[0, pedazo, l1, l2, l3, l4, numero, 0]);
        [cabeza, cuerpo].concat()
    }

    fn entera(partes: &[Vec<u8>]) -> Vec<u8> {
        let antes = [
            INICIO.to_be_bytes().to_vec(),
            medidas(2),
            codigo(1),
            pasos(4),
        ];
        [antes.concat(), partes.concat(), FIN.to_be_bytes().to_vec()].concat()
    }

    pub fn imagen(datos: &[u8]) -> Vec<u8> {
        entera(&[parte(0, 0, b"", datos)])
    }

    fn cabecera(mas: &[Vec<u8>]) -> Vec<u8> {
        let medidas = [0, 0, 0, 1, 0, 0, 0, 1, 0, 1, 7, 7, 0, 0];
        let suyas = [una(b"ihdr", &medidas), una(b"colr", COLOR), mas.concat()];
        una(b"jp2h", &suyas.concat())
    }

    fn una(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        caja(tipo, datos).unwrap()
    }

    fn caja_larga(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        let largo = datos.len() as u64 + 16;
        [&[0, 0, 0, 1], tipo.as_slice(), &largo.to_be_bytes(), datos].concat()
    }

    fn sin_fin(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        [&[0; 4], tipo.as_slice(), datos].concat()
    }

    pub fn con_cajas(cajas: &[Vec<u8>]) -> Vec<u8> {
        [FIRMA, CLASE, &cajas.concat()].concat()
    }

    /// El mismo, ya limpio.
    pub fn limpio_con(datos: &[u8]) -> Vec<u8> {
        con_cajas(&[cabecera(&[]), una(b"jp2c", &imagen(datos))])
    }

    #[test]
    fn quita_las_cajas_con_datos_y_deja_la_imagen_igual() {
        let imagen = &imagen(b"datos uuid");
        let comentario = segmento(COMENTARIO, SECRETO);
        let con_comentario = entera(&[comentario, parte(0, 0, b"", b"datos uuid")]);
        let limpio = limpio_con(b"datos uuid");
        let corta = una(b"jp2c", imagen);
        for (datos, codigo) in [
            (una(b"uuid", SECRETO), corta.clone()),
            (una(b"xml ", SECRETO), caja_larga(b"jp2c", imagen)),
            (caja_larga(b"uuid", SECRETO), sin_fin(b"jp2c", imagen)),
            (una(b"uinf", SECRETO), corta.clone()),
            (una(b"asoc", SECRETO), corta.clone()),
            (una(b"rreq", SECRETO), corta.clone()),
            (una(b"nada", SECRETO), corta.clone()),
            (una(b"nada", SECRETO), una(b"jp2c", &con_comentario)),
        ] {
            let con = con_cajas(&[cabecera(&[]), datos, codigo]);
            assert_eq!(jp2_sin_datos(&con), Some(limpio.clone()));
        }
        let al_final = [cabecera(&[]), corta.clone(), sin_fin(b"xml ", SECRETO)];
        assert_eq!(jp2_sin_datos(&con_cajas(&al_final)), Some(limpio.clone()));
        let en_la_clase = una(b"ftyp", b"jpx \0\0\0\0jp2 SECRETO!");
        let otra_clase = [FIRMA, &en_la_clase, &cabecera(&[]), &corta].concat();
        assert_eq!(jp2_sin_datos(&otra_clase), Some(limpio.clone()));
        assert_eq!(jp2_sin_datos(&limpio), Some(limpio));
    }

    #[test]
    fn de_la_cabecera_quedan_las_medidas_y_los_colores() {
        let con =
            |cabecera| jp2_sin_datos(&con_cajas(&[cabecera, una(b"jp2c", &imagen(b"datos"))]));
        let perfil = [&44_u32.to_be_bytes(), &[0; 32][..], b"acsp", &[0; 4]].concat();
        let suyas = [
            una(b"bpcc", &[7]),
            una(b"colr", &[&[2, 0, 0], perfil.as_slice()].concat()),
            una(b"pclr", &[0, 2, 1, 7, 10, 20]),
            una(b"cmap", &[0, 0, 1, 0]),
            una(b"cdef", &[0, 1, 0, 0, 0, 0, 0, 1]),
        ];
        let entera = cabecera(&suyas);
        let limpio = con_cajas(&[entera.clone(), una(b"jp2c", &imagen(b"datos"))]);
        assert_eq!(con(entera), Some(limpio.clone()));

        let mut sucias = suyas.to_vec();
        sucias[1] = una(b"colr", &[&[2, 0, 0], perfil.as_slice(), SECRETO].concat());
        sucias.insert(1, una(b"colr", &[&[4, 0, 0], SECRETO].concat()));
        sucias.extend([una(b"lbl ", SECRETO), una(b"res ", SECRETO)]);
        assert_eq!(con(cabecera(&sucias)), Some(limpio));

        for (tipo, datos) in [
            (b"ihdr", &[0; 14][..]),
            (b"bpcc", b"\x07SECRETO"),
            (b"pclr", b"\0\x02\x01\x07\x0A\x14SECRETO"),
            (b"cmap", SECRETO),
            (b"cdef", b"\0\x01\0\0\0\0\0\x01SECRETO"),
            (b"colr", b"\x02\0\0SECRETO"),
        ] {
            assert_eq!(con(cabecera(&[una(tipo, datos)])), None);
        }
        assert_eq!(con(una(b"jp2h", &una(b"colr", COLOR))), None);
        assert_eq!(con(una(b"jp2h", &una(b"ihdr", &[0; 14]))), None);
    }

    #[test]
    fn la_imagen_comprimida_queda_sin_comentarios() {
        let comentario = segmento(COMENTARIO, b"\0\x01SECRETO");
        let sueltos = [
            &comentario[..],
            &segmento(INDICE, SECRETO),
            &segmento(INDICE_DE_PAQUETES, SECRETO),
            &segmento(REGISTRO, SECRETO),
            &segmento(PERFIL_DE_PARTE_15, SECRETO),
        ];
        let paquetes = segmento(PAQUETES_DE_LA_PARTE, SECRETO);
        let de_la_parte = [&comentario[..], &paquetes].concat();
        let suyo = [codigo(2), pasos(7)].concat();
        let primera = |antes: &[u8]| parte(0, 0, antes, b"\xFF\x91\0\x04\0\0 primera");
        let segunda = |antes: &[u8]| parte(1, 0, &[&suyo, antes].concat(), b"segunda");
        let tercera = parte(1, 1, b"", b"tercera");
        let limpia = entera(&[primera(b""), segunda(b""), tercera.clone()]);
        let sucia = entera(&[
            sueltos.concat(),
            primera(&de_la_parte),
            segunda(&de_la_parte),
            tercera,
        ]);

        assert_eq!(imagen_limpia(&limpia).as_ref(), Some(&limpia));
        for cola in [&b""[..], SECRETO] {
            let con_cola = [&sucia, cola].concat();
            assert_eq!(jp2_sin_datos(&con_cola).as_ref(), Some(&limpia));
        }
    }

    #[test]
    fn sin_un_largo_que_sirva_la_parte_acaba_en_la_marca_del_final() {
        let comentario = segmento(COMENTARIO, SECRETO);
        for (dicho, queda) in [(0_u32, 0_u32), (900, 900 - comentario.len() as u32)] {
            let con_largo = |antes: &[u8], largo: u32| {
                let mut datos = entera(&[parte(0, 0, antes, b"datos")]);
                let lugar = datos.len() - 2 - 5 - 2 - antes.len() - 6;
                datos[lugar..][..4].copy_from_slice(&largo.to_be_bytes());
                datos
            };
            let sucia = [con_largo(&comentario, dicho), SECRETO.to_vec()].concat();
            assert_eq!(imagen_limpia(&sucia), Some(con_largo(b"", queda)));
        }
        let cortada = imagen(b"datos");
        let cortada = &cortada[..cortada.len() - 4];
        assert_eq!(imagen_limpia(cortada).as_deref(), Some(cortada));
    }

    #[test]
    fn lo_que_no_se_entiende_se_dice() {
        let en_cajas = |cajas: &[Vec<u8>]| con_cajas(cajas);
        let corta = una(b"jp2c", &imagen(b"datos"));
        let buena = parte(0, 0, b"", b"datos");
        let sin_marca = |marca: u16| entera(&[segmento(marca, SECRETO), buena.clone()]);
        for malo in [
            b"no soy una imagen".to_vec(),
            en_cajas(&[vec![0, 0, 9]]),
            en_cajas(&[vec![0, 0, 0, 7], b"xml ".to_vec()]),
            en_cajas(&[vec![0, 0, 0, 90], b"xml ".to_vec()]),
            en_cajas(&[vec![0, 0, 0, 1], b"xml ".to_vec(), vec![0; 8]]),
            en_cajas(&[vec![0, 0, 0, 1], b"xml ".to_vec(), vec![0xFF; 8]]),
            en_cajas(&[cabecera(&[]), corta.clone(), una(b"ftbl", b"")]),
            en_cajas(&[cabecera(&[]), corta.clone(), corta.clone()]),
            en_cajas(&[cabecera(&[]), cabecera(&[]), corta.clone()]),
            en_cajas(&[cabecera(&[])]),
            en_cajas(&[corta]),
            entera(&[]),
            // Una marca que no se conoce, otra fuera de lugar y las que traen más de lo que dicen.
            sin_marca(0xFF77),
            sin_marca(MEDIDAS),
            sin_marca(CODIGO),
            sin_marca(PASOS),
            sin_marca(ORDEN),
            sin_marca(REGION),
            sin_marca(FUNCIONES),
            // Un pedazo que la imagen no tiene, dos partes iguales y datos después del final.
            entera(&[parte(2, 0, b"", SECRETO)]),
            entera(&[buena.clone(), buena.clone()]),
            entera(&[parte(0, 0, b"", b"datos\xFF\xD9SECRETO")]),
            [&imagen(b"datos")[..imagen(b"datos").len() - 2], SECRETO].concat(),
        ] {
            assert_eq!(jp2_sin_datos(&malo), None, "{}", malo.escape_ascii());
        }
        assert!(!contiene(
            &jp2_sin_datos(&imagen(b"datos")).unwrap(),
            SECRETO
        ));
    }
}
