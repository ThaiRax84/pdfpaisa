// Cuántos bits se miran de una vez: caben casi todos los códigos, y de los cortos, varios. Con más, en
// los bloques chicos se tarda más en hacer la tabla que en usarla.
const JUNTOS: u32 = 10;
const JUNTOS_DE_DISTANCIA: u32 = 8;
const JUNTOS_DE_LARGOS: u32 = 7;
const MAS_LARGO: usize = 15;
const FIN_DE_BLOQUE: u16 = 256;
// En una entrada de la tabla: no sigue nada, o sigue un código que no cupo.
const NADA: u16 = 0;
const NO_CUPO: u16 = u16::MAX;
// El orden en que un bloque dice lo que miden los códigos con los que describe los demás.
const ORDEN: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Lo que se supo de unos datos comprimidos con Deflate.
#[derive(Debug, PartialEq)]
pub enum Recorrido {
    /// Cuántos bytes hay que leer para inflarlos.
    Entero { leidos: usize },
    /// Se acaban antes de su final: se leen todos.
    Cortado,
}

enum Tropiezo {
    SeAcabo,
    MalEscrito,
}

use Tropiezo::{MalEscrito, SeAcabo};

/// Busca dónde acaban sin escribir lo que inflan: en una foto grande eso cuesta diez veces más. `None`
/// si están mal escritos, con las mismas reglas de zlib.
pub fn recorrer(datos: &[u8]) -> Option<Recorrido> {
    let mut lector = Lector::de(datos);
    match lector.bloques() {
        Ok(()) => Some(Recorrido::Entero {
            leidos: lector.leidos(),
        }),
        Err(SeAcabo) => Some(Recorrido::Cortado),
        Err(MalEscrito) => None,
    }
}

struct Lector<'a> {
    datos: &'a [u8],
    lugar: usize,
    bits: u64,
    hay: u32,
}

impl<'a> Lector<'a> {
    fn de(datos: &'a [u8]) -> Self {
        Self {
            datos,
            lugar: 0,
            bits: 0,
            hay: 0,
        }
    }

    /// Junta al menos 56 bits, si quedan: alcanzan para una copia con todo lo que lleva.
    #[inline]
    fn llenar(&mut self) {
        let resto = &self.datos[self.lugar..];
        if let Some(ocho) = resto.first_chunk() {
            self.bits |= u64::from_le_bytes(*ocho) << self.hay;
            self.lugar += ((63 - self.hay) >> 3) as usize;
            self.hay |= 56;
            return;
        }
        for &byte in resto {
            if self.hay > 56 {
                break;
            }
            self.bits |= u64::from(byte) << self.hay;
            self.hay += 8;
            self.lugar += 1;
        }
    }

    #[inline]
    fn gastar(&mut self, cuantos: u32) -> Result<(), Tropiezo> {
        self.hay = self.hay.checked_sub(cuantos).ok_or(SeAcabo)?;
        self.bits >>= cuantos;
        Ok(())
    }

    #[inline]
    fn tomar(&mut self, cuantos: u32) -> Result<u32, Tropiezo> {
        let valor = self.bits as u32 & ((1 << cuantos) - 1);
        self.gastar(cuantos)?;
        Ok(valor)
    }

    fn leidos(&self) -> usize {
        self.lugar - (self.hay / 8) as usize
    }

    fn bloques(&mut self) -> Result<(), Tropiezo> {
        let mut salen = 0;
        loop {
            self.llenar();
            let es_el_ultimo = self.tomar(1)? == 1;
            match self.tomar(2)? {
                0 => salen += self.sin_comprimir()?,
                1 => {
                    let mut largos = [8; 288];
                    largos[144..256].fill(9);
                    largos[256..280].fill(7);
                    let codigos = Codigos::de(&largos, false, JUNTOS)?;
                    let distancias = Codigos::de(&[5; 32], false, JUNTOS_DE_DISTANCIA)?;
                    self.bloque(&codigos.con_varios(), &codigos, &distancias, &mut salen)?;
                }
                2 => {
                    let (codigos, distancias) = self.descripcion()?;
                    self.bloque(&codigos.con_varios(), &codigos, &distancias, &mut salen)?;
                }
                _ => return Err(MalEscrito),
            }
            if es_el_ultimo {
                return Ok(());
            }
        }
    }

    fn sin_comprimir(&mut self) -> Result<u64, Tropiezo> {
        self.gastar(self.hay % 8)?;
        self.llenar();
        let largo = self.tomar(16)?;
        if self.tomar(16)? != largo ^ 0xFFFF {
            return Err(MalEscrito);
        }
        let fin = self.leidos() + largo as usize;
        if fin > self.datos.len() {
            return Err(SeAcabo);
        }
        (self.lugar, self.bits, self.hay) = (fin, 0, 0);
        Ok(largo.into())
    }

    /// Los códigos de un bloque que trae los suyos.
    fn descripcion(&mut self) -> Result<(Codigos, Codigos), Tropiezo> {
        let de_datos = self.tomar(5)? as usize + 257;
        let de_distancia = self.tomar(5)? as usize + 1;
        let descritos = self.tomar(4)? as usize + 4;
        if de_datos > 286 || de_distancia > 30 {
            return Err(MalEscrito);
        }
        let mut largos = [0; 19];
        for &cual in &ORDEN[..descritos] {
            self.llenar();
            largos[cual] = self.tomar(3)? as u8;
        }
        let descriptores = Codigos::de(&largos, false, JUNTOS_DE_LARGOS)?;
        let mut largos = [0_u8; 286 + 30];
        let todos = de_datos + de_distancia;
        let mut van = 0;
        while van < todos {
            self.llenar();
            let (valor, veces) = match descriptores.leer(self)? {
                largo @ 0..16 => (largo as u8, 1),
                16 => {
                    let anterior = van.checked_sub(1).ok_or(MalEscrito)?;
                    (largos[anterior], 3 + self.tomar(2)?)
                }
                17 => (0, 3 + self.tomar(3)?),
                _ => (0, 11 + self.tomar(7)?),
            };
            let hasta = van + veces as usize;
            if hasta > todos {
                return Err(MalEscrito);
            }
            largos[van..hasta].fill(valor);
            van = hasta;
        }
        if largos[usize::from(FIN_DE_BLOQUE)] == 0 {
            return Err(MalEscrito);
        }
        let (de_datos, resto) = largos.split_at(de_datos);
        let codigos = Codigos::de(de_datos, true, JUNTOS)?;
        let distancias = Codigos::de(&resto[..de_distancia], true, JUNTOS_DE_DISTANCIA)?;
        Ok((codigos, distancias))
    }

    fn bloque(
        &mut self,
        varios: &[Entrada],
        codigos: &Codigos,
        distancias: &Codigos,
        salen: &mut u64,
    ) -> Result<(), Tropiezo> {
        let mascara = varios.len() - 1;
        loop {
            self.llenar();
            let mut entrada = varios[self.bits as usize & mascara];
            // Con lo que hay alcanza para tres sin nada más y para uno con su copia.
            for _ in 0..3 {
                if entrada.sigue != NADA {
                    break;
                }
                self.gastar(entrada.bits.into())?;
                *salen += u64::from(entrada.sueltos);
                entrada = varios[self.bits as usize & mascara];
            }
            self.llenar();
            self.gastar(entrada.bits.into())?;
            *salen += u64::from(entrada.sueltos);
            let sigue = match entrada.sigue {
                NADA => continue,
                NO_CUPO => codigos.leer_largo(self)?,
                sigue => sigue,
            };
            match sigue {
                0..FIN_DE_BLOQUE => *salen += 1,
                FIN_DE_BLOQUE => return Ok(()),
                sigue => {
                    let largo = self.largo_de_copia(sigue)?;
                    if self.distancia(distancias)? > *salen {
                        return Err(MalEscrito);
                    }
                    *salen += u64::from(largo);
                }
            }
        }
    }

    #[inline]
    fn largo_de_copia(&mut self, codigo: u16) -> Result<u32, Tropiezo> {
        let codigo = u32::from(codigo) - 257;
        match codigo {
            0..8 => Ok(codigo + 3),
            8..28 => {
                let de_mas = codigo / 4 - 1;
                Ok(((4 + codigo % 4) << de_mas) + 3 + self.tomar(de_mas)?)
            }
            28 => Ok(258),
            _ => Err(MalEscrito),
        }
    }

    #[inline]
    fn distancia(&mut self, distancias: &Codigos) -> Result<u64, Tropiezo> {
        let codigo = u32::from(distancias.leer(self)?);
        match codigo {
            0..4 => Ok(u64::from(codigo) + 1),
            4..30 => {
                let de_mas = codigo / 2 - 1;
                Ok(u64::from(
                    ((2 + codigo % 2) << de_mas) + 1 + self.tomar(de_mas)?,
                ))
            }
            _ => Err(MalEscrito),
        }
    }
}

/// Lo que dicen los próximos bits: cuántos se gastan, cuántos bytes sueltos traen y el código que
/// sigue después de ellos.
#[derive(Clone, Copy)]
struct Entrada {
    bits: u8,
    sueltos: u8,
    sigue: u16,
}

/// Unos códigos de Huffman: con una tabla para los cortos y, para los largos, cuántos hay de cada
/// medida y en qué orden van.
struct Codigos {
    ancho: u32,
    cortos: Vec<(u8, u16)>,
    cuantos: [u16; MAS_LARGO + 1],
    en_orden: Vec<u16>,
}

impl Codigos {
    /// `uno_basta` si se aceptan incompletos cuando solo hay uno, de un bit; en la tabla caben los de
    /// hasta `juntos` bits.
    fn de(largos: &[u8], uno_basta: bool, juntos: u32) -> Result<Self, Tropiezo> {
        let mut cuantos = [0_u16; MAS_LARGO + 1];
        for &largo in largos {
            cuantos[usize::from(largo)] += 1;
        }
        cuantos[0] = 0;
        let mut libres = 1_i32;
        for &de_este in &cuantos[1..] {
            libres = 2 * libres - i32::from(de_este);
            if libres < 0 {
                return Err(MalEscrito);
            }
        }
        let hay_mas_largos = cuantos[2..].iter().any(|&de_este| de_este > 0);
        let ninguno = !hay_mas_largos && cuantos[1] == 0;
        if libres > 0 && !(uno_basta && !hay_mas_largos) && !ninguno {
            return Err(MalEscrito);
        }

        let mut lugares = [0_usize; MAS_LARGO + 2];
        let mut siguientes = [0_u32; MAS_LARGO + 2];
        for largo in 1..=MAS_LARGO {
            let de_este = cuantos[largo];
            lugares[largo + 1] = lugares[largo] + usize::from(de_este);
            siguientes[largo + 1] = (siguientes[largo] + u32::from(de_este)) << 1;
        }
        let mut en_orden = vec![0; largos.len()];
        let el_mas_largo = cuantos.iter().rposition(|&de_este| de_este > 0);
        let ancho = juntos.min(el_mas_largo.unwrap_or(0) as u32);
        let mut cortos = vec![(0, NO_CUPO); 1 << ancho];
        for (simbolo, &largo) in (0..).zip(largos) {
            if largo == 0 {
                continue;
            }
            let cual = usize::from(largo);
            en_orden[lugares[cual]] = simbolo;
            lugares[cual] += 1;
            let codigo = siguientes[cual];
            siguientes[cual] += 1;
            if u32::from(largo) <= ancho {
                // Los códigos vienen con el primer bit abajo.
                let al_reves = codigo.reverse_bits() >> (32 - u32::from(largo));
                let iguales = cortos.iter_mut().skip(al_reves as usize);
                iguales
                    .step_by(1 << largo)
                    .for_each(|corto| *corto = (largo, simbolo));
            }
        }
        Ok(Self {
            ancho,
            cortos,
            cuantos,
            en_orden,
        })
    }

    /// Junta en cada entrada todos los bytes sueltos que quepan.
    fn con_varios(&self) -> Vec<Entrada> {
        (0..self.cortos.len())
            .map(|indice| {
                let mut junta = Entrada {
                    bits: 0,
                    sueltos: 0,
                    sigue: NADA,
                };
                loop {
                    let (largo, simbolo) = self.cortos[indice >> junta.bits];
                    if largo == 0 || u32::from(junta.bits + largo) > self.ancho {
                        if junta.bits == 0 {
                            junta.sigue = NO_CUPO;
                        }
                        return junta;
                    }
                    junta.bits += largo;
                    if simbolo >= FIN_DE_BLOQUE {
                        junta.sigue = simbolo;
                        return junta;
                    }
                    junta.sueltos += 1;
                }
            })
            .collect()
    }

    #[inline]
    fn leer(&self, lector: &mut Lector) -> Result<u16, Tropiezo> {
        let (largo, simbolo) = self.cortos[lector.bits as usize & (self.cortos.len() - 1)];
        if largo == 0 {
            return self.leer_largo(lector);
        }
        lector.gastar(largo.into())?;
        Ok(simbolo)
    }

    /// Bit por bit, para los que no caben en la tabla.
    fn leer_largo(&self, lector: &mut Lector) -> Result<u16, Tropiezo> {
        let (mut codigo, mut primero, mut lugar) = (0, 0, 0);
        for &cuantos in &self.cuantos[1..] {
            codigo |= lector.tomar(1)?;
            let cuantos = u32::from(cuantos);
            if codigo < primero + cuantos {
                return Ok(self.en_orden[(lugar + codigo - primero) as usize]);
            }
            lugar += cuantos;
            primero = (primero + cuantos) << 1;
            codigo <<= 1;
        }
        Err(MalEscrito)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use flate2::{Compression, write::DeflateEncoder};
    use std::io::Write;

    fn comprimir(datos: &[u8], nivel: u32) -> Vec<u8> {
        let mut escritor = DeflateEncoder::new(Vec::new(), Compression::new(nivel));
        escritor.write_all(datos).unwrap();
        escritor.finish().unwrap()
    }

    /// Bytes que se repiten más mientras menor sea `variedad`.
    fn datos(cuantos: usize, variedad: u32) -> Vec<u8> {
        let mut azar = 7_u32;
        let mut siguiente = || {
            azar = azar.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            azar >> 16
        };
        (0..cuantos)
            .map(|_| (siguiente() % (siguiente() % variedad + 1)) as u8)
            .collect()
    }

    #[test]
    fn encuentra_el_final_de_lo_que_sea() {
        for variedad in [1, 2, 20, 256, 60_000] {
            for cuantos in [0, 1, 300, 5_000, 150_000] {
                let datos = datos(cuantos, variedad);
                for nivel in [0, 1, 6, 9] {
                    let comprimido = comprimir(&datos, nivel);
                    let entero = Some(Recorrido::Entero {
                        leidos: comprimido.len(),
                    });
                    for cola in [&b""[..], b"x", b"SECRETO que viene despues"] {
                        let con_cola = [&comprimido, cola].concat();
                        assert_eq!(recorrer(&con_cola), entero, "{variedad} {cuantos} {nivel}");
                    }
                    for hasta in [comprimido.len() / 2, comprimido.len() - 1] {
                        let cortado = recorrer(&comprimido[..hasta]);
                        assert_eq!(cortado, Some(Recorrido::Cortado), "{cuantos} {nivel}");
                    }
                }
            }
        }
    }

    #[test]
    fn lo_mal_escrito_se_dice() {
        for malo in [
            // Un tipo de bloque que no hay, un largo que no cuadra con su copia y una copia de antes
            // del principio.
            &b"\x07SECRETO"[..],
            b"\x01\x05\0\0\0SECRETO",
            b"\x03\x02\0SECRETO",
            // Unos códigos que no alcanzan para todo lo que se puede leer.
            b"\x05\0\x02\0SECRETO SECRETO",
        ] {
            assert_eq!(recorrer(malo), None, "{}", malo.escape_ascii());
        }
    }
}
