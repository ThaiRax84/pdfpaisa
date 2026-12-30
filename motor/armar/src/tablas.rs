//! Qué nombre de glifo da cada tabla de códigos del estándar PDF.

pub const CIFRAS: &str = "zero one two three four five six seven eight nine";
/// Las letras de `À` a `ÿ`, en el orden de Unicode.
pub const CON_ACENTO: &str = "\
    Agrave Aacute Acircumflex Atilde Adieresis Aring AE Ccedilla Egrave Eacute Ecircumflex \
    Edieresis Igrave Iacute Icircumflex Idieresis Eth Ntilde Ograve Oacute Ocircumflex \
    Otilde Odieresis multiply Oslash Ugrave Uacute Ucircumflex Udieresis Yacute Thorn \
    germandbls agrave aacute acircumflex atilde adieresis aring ae ccedilla egrave eacute \
    ecircumflex edieresis igrave iacute icircumflex idieresis eth ntilde ograve oacute \
    ocircumflex otilde odieresis divide oslash ugrave uacute ucircumflex udieresis yacute \
    thorn ydieresis";
const ANTES_DE_LAS_CIFRAS: &str = "\
    space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft \
    parenright asterisk plus comma hyphen period slash";
const TRAS_LAS_CIFRAS: &str = "\
    colon semicolon less equal greater question at A B C D E F G H I J K L M N O P Q R S T \
    U V W X Y Z bracketleft backslash bracketright asciicircum underscore grave a b c d e \
    f g h i j k l m n o p q r s t u v w x y z braceleft bar braceright asciitilde";

/// Tramos de códigos seguidos: desde cuál y los nombres. Gana el primero que tenga el código.
type Tabla = &'static [(u8, &'static str)];

const STANDARD: Tabla = &[
    (0x27, "quoteright"),
    (0x60, "quoteleft"),
    (0x20, ANTES_DE_LAS_CIFRAS),
    (0x30, CIFRAS),
    (0x3A, TRAS_LAS_CIFRAS),
    (
        0xA1,
        "exclamdown cent sterling fraction yen florin section currency quotesingle quotedblleft \
    guillemotleft guilsinglleft guilsinglright fi fl",
    ),
    (0xB1, "endash dagger daggerdbl periodcentered"),
    (
        0xB6,
        "paragraph bullet quotesinglbase quotedblbase quotedblright guillemotright ellipsis \
    perthousand",
    ),
    (0xBF, "questiondown"),
    (
        0xC1,
        "grave acute circumflex tilde macron breve dotaccent dieresis",
    ),
    (0xCA, "ring cedilla"),
    (0xCD, "hungarumlaut ogonek caron emdash"),
    (0xE1, "AE"),
    (0xE3, "ordfeminine"),
    (0xE8, "Lslash Oslash OE ordmasculine"),
    (0xF1, "ae"),
    (0xF5, "dotlessi"),
    (0xF8, "lslash oslash oe germandbls"),
];
const WIN_ANSI: Tabla = &[
    (0x20, ANTES_DE_LAS_CIFRAS),
    (0x30, CIFRAS),
    (0x3A, TRAS_LAS_CIFRAS),
    (0xC0, CON_ACENTO),
    (
        0x7F,
        "bullet Euro bullet quotesinglbase florin quotedblbase ellipsis dagger daggerdbl \
    circumflex perthousand Scaron guilsinglleft OE bullet Zcaron bullet bullet quoteleft \
    quoteright quotedblleft quotedblright bullet endash emdash tilde trademark scaron \
    guilsinglright oe bullet zcaron Ydieresis space exclamdown cent sterling currency yen \
    brokenbar section dieresis copyright ordfeminine guillemotleft logicalnot hyphen \
    registered macron degree plusminus twosuperior threesuperior acute mu paragraph \
    periodcentered cedilla onesuperior ordmasculine guillemotright onequarter onehalf \
    threequarters questiondown",
    ),
];
const MAC_ROMAN: Tabla = &[
    (0x20, ANTES_DE_LAS_CIFRAS),
    (0x30, CIFRAS),
    (0x3A, TRAS_LAS_CIFRAS),
    (
        0x80,
        "Adieresis Aring Ccedilla Eacute Ntilde Odieresis Udieresis aacute agrave acircumflex \
    adieresis atilde aring ccedilla eacute egrave ecircumflex edieresis iacute igrave \
    icircumflex idieresis ntilde oacute ograve ocircumflex odieresis otilde uacute ugrave \
    ucircumflex udieresis dagger degree cent sterling section bullet paragraph germandbls \
    registered copyright trademark acute dieresis notequal AE Oslash infinity plusminus \
    lessequal greaterequal yen mu partialdiff summation product pi integral ordfeminine \
    ordmasculine Omega ae oslash questiondown exclamdown logicalnot radical florin \
    approxequal Delta guillemotleft guillemotright ellipsis space Agrave Atilde Otilde OE \
    oe endash emdash quotedblleft quotedblright quoteleft quoteright divide lozenge \
    ydieresis Ydieresis fraction currency guilsinglleft guilsinglright fi fl daggerdbl \
    periodcentered quotesinglbase quotedblbase perthousand Acircumflex Ecircumflex Aacute \
    Edieresis Egrave Iacute Icircumflex Idieresis Igrave Oacute Ocircumflex apple Ograve \
    Uacute Ucircumflex Ugrave dotlessi circumflex tilde macron breve dotaccent ring \
    cedilla hungarumlaut ogonek caron",
    ),
];

/// El nombre que `tabla` da a `codigo`; `None` si no le da ninguno o no es de las conocidas.
pub fn nombre_de(tabla: &[u8], codigo: u8) -> Option<&'static [u8]> {
    let tramos = match tabla {
        b"StandardEncoding" => STANDARD,
        b"WinAnsiEncoding" => WIN_ANSI,
        b"MacRomanEncoding" => MAC_ROMAN,
        _ => return None,
    };
    tramos.iter().find_map(|(desde, nombres)| {
        let lugar = codigo.checked_sub(*desde)?;
        let nombre = nombres.split(' ').nth(lugar.into())?;
        Some(nombre.as_bytes())
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn cada_tabla_da_sus_nombres() {
        let casos: [(&str, &[(u8, &str)]); 3] = [
            (
                "StandardEncoding",
                &[
                    (0x20, "space"),
                    (0x27, "quoteright"),
                    (0x39, "nine"),
                    (0x41, "A"),
                    (0x60, "quoteleft"),
                    (0x7E, "asciitilde"),
                    (0xAF, "fl"),
                    (0xB4, "periodcentered"),
                    (0xBD, "perthousand"),
                    (0xCF, "caron"),
                    (0xE3, "ordfeminine"),
                    (0xFB, "germandbls"),
                ],
            ),
            (
                "WinAnsiEncoding",
                &[
                    (0x27, "quotesingle"),
                    (0x60, "grave"),
                    (0x80, "Euro"),
                    (0xA0, "space"),
                    (0xBF, "questiondown"),
                    (0xC0, "Agrave"),
                    (0xF1, "ntilde"),
                    (0xFF, "ydieresis"),
                ],
            ),
            (
                "MacRomanEncoding",
                &[
                    (0x3A, "colon"),
                    (0x80, "Adieresis"),
                    (0x96, "ntilde"),
                    (0xFF, "caron"),
                ],
            ),
        ];
        for (tabla, pares) in casos {
            for &(codigo, nombre) in pares {
                let dado = nombre_de(tabla.as_bytes(), codigo);
                assert_eq!(dado, Some(nombre.as_bytes()), "{tabla} {codigo:x}");
            }
        }
        for (tabla, codigo) in [
            ("StandardEncoding", 0x7F),
            ("StandardEncoding", 0xB0),
            ("WinAnsiEncoding", 0x1F),
            ("Identity-H", 0x41),
        ] {
            assert_eq!(
                nombre_de(tabla.as_bytes(), codigo),
                None,
                "{tabla} {codigo:x}"
            );
        }
    }
}
