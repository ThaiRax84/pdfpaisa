// Una caja: su largo en cuatro bytes, su tipo en otros cuatro y, si el largo es 1, el de verdad en
// los ocho que siguen.
const TIPO: usize = 4;
const CORTA: usize = 8;
const LARGA: usize = 16;
const FIRMA: &[u8] = b"\0\0\0\x0cjP  \r\n\x87\n";
// Lo que abre una imagen que viene sola, sin cajas.
const SIN_CAJAS: &[u8] = b"\xff\x4f\xff\x51";

// Lo que hace falta para ver la imagen. Fuera quedan `uuid`, `xml `, `uinf` y las demás, que traen
// ubicación, autor o textos.
const SE_QUEDAN: [&[u8]; 10] = [
    b"jP  ", b"ftyp", b"rreq", b"jp2h", b"jp2c", b"jpch", b"jplh", b"comp", b"copt", b"inst",
];
// Dice en qué byte del archivo están los pedazos: quitar algo antes los movería.
const CON_LUGARES: &[u8] = b"ftbl";

/// El JPEG 2000 sin las cajas que no son de la imagen; `None` si las cajas no se entienden.
pub fn jp2_sin_datos(jp2: &[u8]) -> Option<Vec<u8>> {
    if jp2.starts_with(SIN_CAJAS) {
        return Some(jp2.to_vec());
    }
    if !jp2.starts_with(FIRMA) {
        return None;
    }
    let mut limpio = Vec::with_capacity(jp2.len());
    let mut resto = jp2;
    while !resto.is_empty() {
        let (caja, cola) = resto.split_at_checked(largo(resto)?)?;
        let tipo = &caja[TIPO..CORTA];
        if tipo == CON_LUGARES {
            return None;
        }
        if SE_QUEDAN.contains(&tipo) {
            limpio.extend_from_slice(caja);
        }
        resto = cola;
    }
    Some(limpio)
}

/// El largo de la primera caja, con su encabezado.
fn largo(datos: &[u8]) -> Option<usize> {
    let escrito = u32::from_be_bytes(*datos.first_chunk()?);
    datos.get(TIPO..CORTA)?;
    match usize::try_from(escrito).ok()? {
        // La última puede decir que llega hasta el final.
        0 => Some(datos.len()),
        1 => {
            let largo = u64::from_be_bytes(*datos.get(CORTA..)?.first_chunk()?);
            usize::try_from(largo).ok().filter(|&largo| largo >= LARGA)
        }
        largo => (largo >= CORTA).then_some(largo),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn caja(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        let largo = datos.len() as u32 + 8;
        [&largo.to_be_bytes(), tipo.as_slice(), datos].concat()
    }

    fn caja_larga(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        let largo = datos.len() as u64 + 16;
        [&[0, 0, 0, 1], tipo.as_slice(), &largo.to_be_bytes(), datos].concat()
    }

    fn sin_fin(tipo: &[u8; 4], datos: &[u8]) -> Vec<u8> {
        [&[0; 4], tipo.as_slice(), datos].concat()
    }

    #[test]
    fn quita_las_cajas_con_datos_y_deja_la_imagen_igual() {
        let cabecera = [
            FIRMA.to_vec(),
            caja(b"ftyp", b"jp2 "),
            caja(b"jp2h", b"xml  uuid"),
        ]
        .concat();
        let imagen = b"\xff\x4f\xff\x51 uuid";
        for (datos, codigo) in [
            (caja(b"uuid", b"SECRETO"), caja(b"jp2c", imagen)),
            (caja(b"xml ", b"SECRETO"), caja_larga(b"jp2c", imagen)),
            (caja_larga(b"uuid", b"SECRETO"), sin_fin(b"jp2c", imagen)),
            (caja(b"uinf", b"SECRETO"), caja(b"jp2c", imagen)),
            (caja(b"asoc", b"SECRETO"), caja(b"jp2c", imagen)),
        ] {
            let con = [cabecera.clone(), datos, codigo.clone()].concat();
            assert_eq!(
                jp2_sin_datos(&con),
                Some([cabecera.clone(), codigo].concat())
            );
        }
        let al_final = [
            cabecera.clone(),
            caja(b"jp2c", imagen),
            sin_fin(b"xml ", b"SECRETO"),
        ];
        let limpio = [cabecera.clone(), caja(b"jp2c", imagen)].concat();
        assert_eq!(jp2_sin_datos(&al_final.concat()), Some(limpio));
    }

    #[test]
    fn lo_que_no_se_entiende_se_dice() {
        let firma = FIRMA.to_vec();
        for malo in [
            b"no soy una imagen".to_vec(),
            [firma.clone(), vec![0, 0, 0]].concat(),
            [firma.clone(), vec![0, 0, 0, 7], b"xml ".to_vec()].concat(),
            [firma.clone(), vec![0, 0, 0, 90], b"xml ".to_vec()].concat(),
            [
                firma.clone(),
                vec![0, 0, 0, 1],
                b"xml ".to_vec(),
                vec![0; 8],
            ]
            .concat(),
            [
                firma.clone(),
                vec![0, 0, 0, 1],
                b"xml ".to_vec(),
                vec![0xFF; 8],
            ]
            .concat(),
            [firma, caja(b"ftbl", b""), caja(b"uuid", b"SECRETO")].concat(),
        ] {
            assert_eq!(jp2_sin_datos(&malo), None, "{malo:02X?}");
        }
    }
}
