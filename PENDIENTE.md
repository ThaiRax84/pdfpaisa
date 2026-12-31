# Pendiente

Rama `avance/motor-7`, 31 de diciembre de 2026. Todavía no se publica ni se usa con documentos delicados: ver «Por qué».

## Qué está hecho

- **Pantalla:** las once herramientas, en computadora y celular, con el fondo verde petróleo. Falta el visto bueno final.
- **Motor:** une, divide, gira, numera, marca, limpia y dibuja. Corregido hasta `604970a` y sin comentarios de más.
- **A, una sola lista de hojas:** la descarga usa la lista que entrega el que dibuja y cada hoja hereda por el camino del árbol que llega a ella. En la muestra, las primeras tres hojas de cada PDF se ven igual en la miniatura y en la descarga, salvo dos a las que se les quita un anexo.
- **C, aviso en notas sin dibujo propio:** si una nota de las que Chrome o Firefox pintan solos se queda sin un dibujo que hayro sepa mostrar, hay `dudas`. En la muestra son 25 PDF más: los 24 que se esperaban y `issue14438.pdf`, con trazos vacíos en una caja de 0×0.
- **B, solo sale lo que está en la tabla:** `motor/armar/src/tabla.rs` dice qué claves pasan en cada tipo de objeto, también en lo escrito dentro del contenido. De los 1,136 PDF de la muestra, ninguno saca autor, fecha, programa ni ruta por una clave que no se ve ni se abre (antes, 33).
- **Pasa todo:** 232 pruebas de Rust, 218 de JavaScript, `fmt`, `clippy` y `verificar`. En la HP las de pantalla corrieron con Edge, porque no tiene Chrome: falta repetirlas con Chrome.

### Lo que se sabe de A

- Una hoja de la lista que el que arma no puede leer da error solo si se elige; las demás del archivo sí salen.
- También hay `dudas` si el árbol pasa por algo que el que arma no pudo leer, tuvo que enmendar o tomó de una versión que quizá no es la que usa hayro.
- Sin aviso queda un caso raro: una hoja definida dos veces en un PDF cuyo índice está mal escrito y solo uno de los dos motores lo entiende. Ya pasaba antes de A.
- Una hoja con `Subtype` cuenta si su `Type` es `Page`. Sin ese `Type`, es una nota.
- Con una clave repetida en el mismo diccionario, o con recursos a los que se llega por dos referencias seguidas, hayro lee distinto a los demás visores: la descarga queda como el original y la miniatura no. No avisa.
- El contenido de cada hoja es igual en los dos motores en todos los PDF de la muestra que abren y salen, menos en `issue22487.pdf`: viene en Brotli, que hayro no descomprime y lopdf sí. La descarga trae el contenido completo.
- Dudas en la muestra: 19 al sacar la primera hoja y 22 al sacar hasta 40. Dos nacen de A: `issue9418.pdf`, cuyo catálogo no está donde dice, y `poppler-395-0-fuzzed.pdf`, que antes daba error.
- Exportar los PDF más grandes de la muestra tarda 1 % más que antes de A.

### Lo que se sabe de B

- La primera hoja se ve distinta de su original, sin dudas, en 71 PDF con PDFium y en 17 con pdf.js. Todos venían de antes de A, y son dos menos con PDFium y uno menos con pdf.js. Casi todos son formularios, porque los campos se pintan en la hoja como los dibuja hayro.
- Dudas en la muestra: 46 al sacar la primera hoja y 49 al sacar hasta 40. De B nacen dos: `issue4575.pdf`, una imagen con la altura mal escrita, e `issue18894.pdf`, cuyo contenido trae sus propios recursos, que solo Firefox usa.
- Exportar los PDF más grandes tarda 4 % más que antes de B.
- Una acción que no está en la tabla no sale y no da dudas, como antes: lo que se ve no cambia. Tampoco salen las apariencias de una nota al pasar el ratón o al hacer clic (`R` y `D`), ni el destello de una liga (`H`).
- Un diccionario partido entre dos contenidos de la hoja pasa entero al segundo. Si queda abierto más de 4 KB, o si por eso habría que repetir más de 8 MB, la hoja queda como estaba y hay `dudas`.
- Una marca mal escrita dentro del contenido también da `dudas`: hayro se traga lo que sigue y, ya limpia, se vería.
- Cada tipo de la tabla y cada pieza de B se quitó o se abrió por separado, y al menos una prueba lo notó. No se notan `Campo` ni la vista de las capas: nunca se copian.

## Por qué

Una revisión independiente rechazó el motor por dos causas y un aviso que faltaba. A, B y C ya están corregidas. Falta que otra revisión independiente lo confirme.

## Qué sigue

1. Volver a pedir una revisión independiente. No cambian `herramientas/verificar.mjs`, `permitido.json`, `deny.toml`, `web/_headers`, `web/sw.js`, los topes ni los códigos de error que ya existen.
2. Visto bueno de la pantalla.
3. Abrir un PR nuevo: el #1 ya se unió a `main`, con una versión anterior del motor.
4. Agregar `.gitattributes` con fin de línea LF: hoy la construcción difiere entre Windows y Linux.

## Cómo probarlo

Hace falta Rust con `rustup` (la versión sale de `rust-toolchain.toml`), Node 24 y Chrome. Si Chrome no está en el lugar de siempre, su ruta va en la variable `CHROME`.

```sh
git switch avance/motor-7
rustup toolchain install
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
cargo test --locked
node herramientas/construir.mjs
node herramientas/verificar.mjs
node --test --test-concurrency=1 pruebas/*.test.mjs
```

- Con poca memoria, agrega `-j 2` a `cargo`. La primera construcción tarda unos cinco minutos.
- La prueba de 2,000 hojas mide tiempo y falla si la computadora está ocupada: córrela aparte antes de darla por mala.
- Para ver la página: `node herramientas/servir.mjs`, y abre la dirección que imprime.
- La muestra de 1,136 PDF es la carpeta `test/pdfs` de pdf.js:

```sh
git clone --filter=blob:none https://github.com/mozilla/pdf.js ../pdfjs
git -C ../pdfjs checkout bfede9ba0d865d3cabd4e5778938c4864e224865
```

## La tabla

La cumple `motor/armar/src/tabla.rs`. Si cambia una, cambia la otra.

- El tipo lo da el lugar desde el que se llega. Si el lugar permite varios, `Subtype` o `Type` escoge solo entre ellos; si dice otro, no se copia y hay `dudas`.
- Una clave fuera de la tabla no sale y no da dudas. Una de la tabla con otra forma no sale y da dudas.
- `revisar` recorre la descarga con la misma tabla: una clave de más o un campo que quede la detienen.
- `RC` no sale; si trae texto y la nota no tiene `Contents`, hay dudas. De lo de imprenta quedan fuera `HalftoneName` y `MixingHints`.

C es PDFium (Chrome), F es pdf.js (Firefox) y N es hayro, el que dibuja las miniaturas.

Cada clave dice la forma que acepta; con otra forma no se copia. Formas: `n` número · `n*` lista de números · `b` sí o no · `/` nombre · `/*` lista de nombres · `s` cadena técnica · **`T` texto de la persona** · `→X` objeto de tipo X · `→X*` lista. Un nulo pasa siempre. En todo flujo pasan además `Length` (lo escribe el motor), `Filter` `/` `/*` y `DecodeParms` `→Parámetros` `→Parámetros*`.

### Hoja y árbol

| Tipo | Claves |
|---|---|
| Hoja | `Type` `/`, `Parent` `→Árbol` (lo pone el motor), `Resources` `→Recursos`, `MediaBox` `CropBox` `BleedBox` `TrimBox` `ArtBox` `n*`, `Rotate` `UserUnit` `n`, `Contents` `→Contenido` `→Contenido*`, `Group` `→Grupo`, `Annots` `→Nota*` |
| Contenido, Datos | solo las de flujo; un contenido con `Resources` propios da dudas |
| Recursos | `ProcSet` `/*`; `ColorSpace` `→Color`, `ExtGState` `→Estado`, `Font` `→Letra`, `Pattern` `→Trama`, `Properties` `→Propiedad`, `Shading` `→Sombra`, `XObject` `→Imagen` o `→Forma`. Dentro de cada categoría, cualquier nombre |

### Dibujos

| Tipo | Claves |
|---|---|
| Forma (también apariencia, glifo Type3 y grupo de una máscara) | `Type` `Subtype` `/`, `FormType` `n`, `BBox` `Matrix` `n*`, `Resources` `→Recursos`, `Group` `→Grupo`, `OC` `→Propiedad` |
| Imagen | `Type` `Subtype` `Intent` `/`, `Width` `Height` `BitsPerComponent` `SMaskInData` `n`, `ColorSpace` `→Color`, `ImageMask` `Interpolate` `b`, `Mask` `→Imagen` `n*`, `SMask` `→Imagen` `/` (algunos escriben `/None`), `Matte` `Decode` `n*`, `OC` `→Propiedad`. Abreviadas, que leen F y N aunque la norma solo las permite dentro del contenido: `W` `H` `BPC` `n`, `CS` `→Color`, `IM` `I` `b`, `D` `n*`, `DP` `→Parámetros`, `F` solo si es `/` o `/*` |
| Parámetros | `Predictor` `Colors` `BitsPerComponent` `Columns` `EarlyChange` `K` `Rows` `DamagedRowsBeforeError` `ColorTransform` `n`, `EndOfLine` `EncodedByteAlign` `EndOfBlock` `BlackIs1` `b`, `JBIG2Globals` `→Datos` solo si la imagen es JBIG2 |
| Grupo | `Type` `S` `/`, `CS` `→Color`, `I` `K` `b` |
| Trama | `Type` `/`, `PatternType` `PaintType` `TilingType` `XStep` `YStep` `n`, `BBox` `Matrix` `n*`, `Resources` `→Recursos`, `Shading` `→Sombra`, `ExtGState` `→Estado` |
| Sombra | `ShadingType` `BitsPerCoordinate` `BitsPerComponent` `BitsPerFlag` `VerticesPerRow` `n`, `ColorSpace` `→Color`, `CS` `→Color` (F la lee antes que `ColorSpace`), `Background` `BBox` `Domain` `Matrix` `Coords` `Decode` `n*`, `Extend` lista de `b`, `AntiAlias` `b`, `Function` `→Función` `→Función*` |
| Función | `FunctionType` `BitsPerSample` `Order` `N` `n`, `Domain` `Range` `Size` `Encode` `Decode` `C0` `C1` `Bounds` `n*`, `Functions` `→Función*` |
| Estado | `Type` `RI` `/`, `LW` `LC` `LJ` `ML` `FL` `SM` `CA` `ca` `OPM` `n`, `D` `n*`, `SA` `AIS` `TK` `OP` `op` `b`, `BM` `/` `/*`, `Font` `[→Letra n]`, `SMask` `→Máscara` `/`, `TR` `TR2` `→Función` `→Función*` `/` (solo C) |
| Máscara | `Type` `S` `/`, `G` `→Forma`, `BC` `n*`, `TR` `→Función` `/` |

**Color** es un nombre o una lista; manda su primer elemento:

| Primero | Lo demás |
|---|---|
| `CalGray` `CalRGB` `Lab` | diccionario con `WhitePoint` `BlackPoint` `Gamma` `Matrix` `Range`, `n` o `n*` |
| `ICCBased` | flujo con `N` `n`, `Alternate` `→Color`, `Range` `n*` |
| `Indexed` `I` | `→Color`, `n`, tabla `s` o `→Datos` |
| `Pattern` | `→Color` |
| `Separation` `DeviceN` | `/` o `/*`, `→Color`, `→Función`. Del quinto elemento de `DeviceN` pasan `Subtype`, `Colorants` y `Process` |

### Letras

| Tipo | Claves |
|---|---|
| Letra (también la descendiente) | `Type` `Subtype` `/`, `BaseFont` `/` `s`, `FirstChar` `LastChar` `DW` `n`, `Widths` `W` `DW2` `W2` `FontBBox` `FontMatrix` `n*`, `FontDescriptor` `→Descriptor`, `Encoding` `/` `→Codificación` `→CMap`, `ToUnicode` `→CMap` `/`, `DescendantFonts` `→Letra*`, `CIDSystemInfo` `→SistemaCID`, `CIDToGIDMap` `→Datos` `/`, `CharProcs` nombre a `→Forma`, `Resources` `→Recursos` |
| Descriptor | `Type` `/`, `FontName` `/` `s`, `Flags` `ItalicAngle` `Ascent` `Descent` `CapHeight` `XHeight` `StemV` `StemH` `Leading` `AvgWidth` `MaxWidth` `MissingWidth` `FontWeight` `n`, `FontStretch` `/`, `FontBBox` `n*`, `FontFile` `FontFile2` `FontFile3` `→Programa` |
| Programa | `Subtype` `/`, `Length1` `Length2` `Length3` `n` |
| Codificación | `Type` `BaseEncoding` `/`, `Differences` números y nombres |
| CMap | `Type` `/`, `CMapName` `/` `s`, `CIDSystemInfo` `→SistemaCID`, `WMode` `n`, `UseCMap` `→CMap` `/` |
| SistemaCID | `Registry` `Ordering` `s`, `Supplement` `n` |

### Capas

| Tipo | Claves |
|---|---|
| Capas del catálogo | `OCGs` `→Capa*`, `D` con `ON` `OFF` `→Capa*` (`BaseState` ya se resuelve al copiar) |
| Propiedad: capa | `Type` `/`, `Name` **`T`**, `Intent` `/` `/*`, `Usage` con `View/ViewState` y `Print/PrintState` `/` |
| Propiedad: grupo de capas, también si no lo dice pero trae `OCGs` o `VE` | `Type` `P` `/`, `OCGs` `→Capa` `→Capa*`, `VE` lista de `/` y `→Capa` |
| Propiedad: marca | `MCID` `n`, `ActualText` **`T`** (solo C, al copiar texto) |

### Notas

| Tipo | Claves |
|---|---|
| Nota | `Type` `Subtype` `AS` `IT` `RT` `/`, `Rect` `C` `IC` `Border` `QuadPoints` `InkList` `Vertices` `L` `n*`, `F` `CA` `ca` `Q` `Rotate` `n`, `P` `→Hoja`, `AP` `→Apariencias`, `BS` `→Borde`, `OC` `→Propiedad`, `Contents` **`T`**, `DA` `s` `/` solo en `FreeText`, `LE` `/` `/*`, `Open` `b`, `Name` `/` solo en `Text` (F escoge el icono), `Parent` `Popup` `IRT` `→Nota` si es vecina, `A` `→Acción`, `Dest` `→Destino`, `PDFIUM_HasGeneratedAP` `b` (fuera de la norma; C cambia con ella el lugar de un resaltado) |
| Apariencias | `N` `→Forma`, o nombre a `→Forma` |
| Borde | `Type` `S` `/`, `W` `n`, `D` `n*` |
| Acción | `Type` `S` `/`; `GoTo`: `D` `→Destino`; `URI`: `URI` **`T`**; `Named`: `N` `/`; `SetOCGState`: `State` `/` y `→Capa`, `PreserveRB` `b` |
| Destino | lista de `→Hoja`, `/` y `n`, o diccionario con `D` |

**Campo**, solo dentro del motor: se pinta en la hoja y nunca sale. Para pintarlo hacen falta `Subtype` `Rect` `F` `AP` `AS` `OC` `Parent` `FT` `Ff` `V` `Opt` `DA` `Q` `MK`, y `DR` del formulario.

