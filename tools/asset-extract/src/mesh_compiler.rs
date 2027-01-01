//! Compila las display lists de la referencia a mallas indexadas (ADR-009 / M11).
//!
//! # El intérprete se ejecuta aquí, no en la placa
//!
//! La referencia guarda su geometría como programas para el RSP: un `Vtx[]` con los vértices y
//! un `Gfx[]` con órdenes que los cargan en una caché y emiten triángulos por índice. Los ports
//! de PC reimplementan ese intérprete y lo corren en cada frame.
//!
//! RM64 no lo hace. Esta herramienta **recorre la display list una vez, en el PC**, y emite
//! triángulos indexados que el rasterizador dibuja sin saber que existió un microcódigo.
//!
//! # Por qué se lee el código C y no el binario del cartucho
//!
//! Las macros `gsSP1Triangle` codifican los índices multiplicados —por dos con F3DEX, por diez
//! con F3D— porque así los quiere el hardware. **Leyendo el fuente ese factor no existe**: los
//! argumentos de la macro son los índices lógicos, y el problema de saber qué microcódigo se
//! compiló desaparece entero. Es la razón principal para parsear texto en vez de datos.
//!
//! # Lo que se ignora, y no es descuido
//!
//! Todo lo que no cambia la geometría: modos de render, combinadores de textura, matrices,
//! iluminación. Esos importan para el color final y RM64 todavía no textura. Lo que **no** se
//! puede ignorar son `gsSPVertex`, `gsSP1Triangle` y `gsSP2Triangles`: son la geometría.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use rm64_assets::Vertex;

/// Material e iluminación activos en el RSP/RDP en el instante de emitir un vértice.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct MetaVertice {
    /// Si `G_LIGHTING` estaba encendido (o había una luz `Lights1` activa) al emitir el vértice.
    pub iluminado: bool,
    /// Si la display list apagó explícitamente `G_LIGHTING` (`gsSPClearGeometryMode(G_LIGHTING)`).
    pub luz_apagada_explicita: bool,
    /// Símbolo C del `Lights1` activo en ese punto, si había alguno cargado.
    pub luz: Option<String>,
    /// Textura activa si `gsSPTexture` estaba habilitado (`G_ON`) al emitir el vértice.
    pub textura: Option<TexturaActiva>,
}

/// Una malla ya resuelta: vértices propios e índices que los referencian.
#[derive(Clone, Debug, Default)]
pub struct CompiledMesh {
    /// El nombre de la display list de la que salió, para poder rastrearla.
    pub name: String,
    /// Vértices sin repetir.
    pub vertices: Vec<Vertex>,
    /// Estado de material por vértice (paralelo 1:1 a [`CompiledMesh::vertices`]).
    pub meta_vertices: Vec<MetaVertice>,
    /// Índices, de tres en tres.
    pub indices: Vec<u16>,
    /// Si los cuatro bytes de color de sus vértices son en realidad una normal.
    ///
    /// Sale del bit `G_LIGHTING` del modo de geometría vigente cuando se emitieron los
    /// triángulos, no de los vértices. Ver `rm64_assets::mesh_flags::NORMALS`.
    pub normals: bool,
    /// Si algún triángulo de la malla se emitió con `G_CULL_BACK` apagado (doble cara).
    pub two_sided: bool,
    /// Con qué textura se dibuja, si la lista puso alguna.
    ///
    /// **Solo los metadatos.** Los píxeles no están: ver la nota del módulo.
    pub textura: Option<TexturaActiva>,
    /// Con qué luz se ilumina, si la lista cargó alguna.
    ///
    /// A diferencia de la textura, **el dato sí está entero**: un `Lights1` son nueve números en
    /// el propio código C, no una imagen que haya que sacar de una ROM.
    pub luz: Option<LuzActiva>,
    /// Último `Lights1` que quedó cargado en el RSP al terminar esta display list.
    ///
    /// Permite propagar luces heredadas entre hermanos de un `GeoLayout` (p. ej. `mario_butt` ->
    /// `mario_torso`, `mario_left_arm` -> `mario_left_forearm_shared_dl`).
    pub luz_final: Option<String>,
}

impl CompiledMesh {
    /// Cuántos triángulos tiene.
    #[must_use]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Tamaño del búfer de vértices que se simula.
///
/// **El microcódigo de SM64 es el F3D viejo y su caché son dieciséis entradas** (`GRUCODE ?=
/// f3d_old` en el Makefile; comprobado además contando todos los `gsSPVertex` de `levels/` y
/// `actors/`: ninguno carga más de dieciséis). Aquí se reservan treinta y dos por holgura: un
/// índice que se saliera de dieciséis significaría que el parseo se ha desincronizado, y con
/// el doble de sitio eso se manifiesta como un hueco vacío —triángulo descartado— en vez de
/// como un vértice de otra tanda leído por error.
const CACHE: usize = 32;

/// Profundidad de la pila de display lists del microcódigo.
///
/// Diez niveles (`displayListStack` son 42 bytes y el tope está en el desplazamiento 36). La
/// profundidad real de los datos de la referencia es tres, así que esto no se alcanza nunca —
/// pero el comportamiento al pasarse importa: el RSP **descarta la llamada** y sigue con el
/// comando siguiente, no aborta.
const PILA_DL: usize = 10;

/// Una definicion de luz de la referencia: ambiente, difusa y direccion.
///
/// # Los nueve numeros de `gdSPDefLights1`
///
/// `gdSPDefLights1(ar,ag,ab, r1,g1,b1, x1,y1,z1)` (`include/PR/gbi.h:1485`) monta un `Lights1`
/// con el color ambiente, el color de la luz direccional y su direccion. La macro duplica cada
/// color en un segundo campo —`col` y `colc`— porque el RSP lee uno y el RDP el otro, pero el
/// dato es el mismo y aqui se guarda una vez.
///
/// **La direccion son bytes con signo.** Un `0x28` es +40 y un `0xd8` es -40; leerlos sin signo
/// pondria todas las luces apuntando al mismo octante.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DefinicionLuz {
    /// Color ambiente, RGB de 0 a 255.
    pub ambiente: [u8; 3],
    /// Color de la luz direccional.
    pub difusa: [u8; 3],
    /// Direccion de la luz, en bytes con signo.
    pub direccion: [i8; 3],
}

/// La luz que el RSP tiene cargada en un punto de la lista.
///
/// # Es estado global, igual que la textura y el modo de iluminacion
///
/// Se carga con dos comandos seguidos —`gsSPLight(&X.l, 1)` para la direccional y
/// `gsSPLight(&X.a, 2)` para la ambiental— y los dos apuntan al mismo simbolo `Lights1`, asi que
/// basta con quedarse con el nombre antes del punto.
///
/// Como la textura, atraviesa llamadas y saltos: hay listas que cargan la luz y saltan a otra que
/// dibuja.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LuzActiva {
    /// El simbolo C del `Lights1`, que es su identidad.
    pub simbolo: String,
}

/// La textura que el RDP tiene puesta en un punto de la lista.
///
/// # Es estado global, como el modo de iluminacion
///
/// La referencia separa las dos mitades: una lista hace `gsDPSetTextureImage` y **salta** a otra
/// que trae el `gsDPSetTileSize` y los triangulos. Buscando el tamano en las lineas de al lado se
/// quedan sin resolver 72 de las 883 texturas del juego —entre ellas las ocho de la salpicadura
/// de agua—, porque su tamano esta en el destino del salto.
///
/// Asi que se lleva en el estado que atraviesa llamadas y saltos, igual que `iluminando`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct TexturaActiva {
    /// El simbolo C de la textura, que es su identidad.
    pub simbolo: String,
    /// Formato: `RGBA`, `IA`, `I`, `CI`.
    pub formato: String,
    /// Tamano de texel: `4b`, `8b`, `16b`, `32b`.
    pub bits: String,
    /// Anchura en texeles, si la lista llego a declararla.
    pub ancho: u16,
    /// Altura en texeles.
    pub alto: u16,
    /// Desplazamiento en bytes dentro de la textura fuente (`(u8*)sym + 0x1000`).
    pub byte_offset: u32,
    /// Banderas `rm64_assets::tex_flags` (`CLAMP_S/T`, `MIRROR_S/T`, `DECAL`).
    pub flags: u16,
}

/// El estado del RSP y del RDP que importa para reconstruir una malla.
///
/// Vértices cargados, si la iluminación está encendida, y qué textura hay puesta. Los tres
/// atraviesan llamadas y saltos porque en la máquina real son globales: una lista puede fijar la
/// textura y **saltar** a otra que dibuja, y de hecho es lo que hace la referencia.
///
/// Lo que sigue fuera —combinadores, modos de mezcla— decide el aspecto y no la forma.
#[derive(Clone)]
struct Estado {
    /// La caché de vértices, que es global y sobrevive a las llamadas.
    cache: [Option<Vertex>; CACHE],
    /// Si `G_LIGHTING` está encendido, y por tanto los cuatro bytes del vértice son una normal.
    iluminando: bool,
    /// Si una orden explícita apagó `G_LIGHTING` en este recorrido.
    luz_apagada_explicita: bool,
    /// Si `G_CULL_BACK` está activo (encendido por defecto en `init_rcp` de SM64).
    cull_back: bool,
    /// Si `G_TEXTURE_GEN` está activo (generación esférica de UV desde normales para estrellas, gorra metálica, espejos).
    tex_gen: bool,
    /// Color `ENVIRONMENT` vigente (`gsDPSetEnvColor(r, g, b, a)`, `TEX-05`).
    env_color: [u8; 4],
    /// Si el combinador reemplaza RGB por `ENVIRONMENT` (`G_CC_FADEA`, `TEX-20`).
    reemplaza_env_rgb: bool,
    /// Si el combinador modula RGB por `ENVIRONMENT` (`G_CC_FADE`).
    usa_env_rgb: bool,
    /// Si el combinador reemplaza el alfa por `ENVIRONMENT` (`*FADE` / `*FADEA != G_CC_FADE`, `TEX-21`).
    reemplaza_env_alpha: bool,
    /// Si el combinador modula el alfa de vértice por `ENVIRONMENT` (`G_CC_FADE`).
    usa_env_alpha: bool,
    /// Si el muestreo de textura del RSP está habilitado (`gsSPTexture(..., G_ON)`).
    textura_habilitada: bool,
    /// Escala S (`gsSPTexture`, `0xFFFF` ≈ 1.0).
    scale_s: u16,
    /// Escala T (`gsSPTexture`, `0xFFFF` ≈ 1.0).
    scale_t: u16,
    /// Banderas vigentes de direccionamiento de tile (`CLAMP_S/T`, `MIRROR_S/T`).
    tile_flags: u16,
    /// Banderas vigentes del combinador del RDP (`DECAL` o `BLEND_SHADE`).
    combine_flags: u16,
    /// La textura puesta, si hay alguna. Ver [`TexturaActiva`].
    textura: Option<TexturaActiva>,
    /// La luz cargada, si hay alguna. Ver [`LuzActiva`].
    luz: Option<LuzActiva>,
}

impl Default for Estado {
    fn default() -> Self {
        Self {
            cache: [None; CACHE],
            // Apagada: es el caso mayoritario de la geometría de nivel, que va pintada con
            // color de vértice.
            iluminando: false,
            luz_apagada_explicita: false,
            cull_back: true,
            tex_gen: false,
            env_color: [255, 255, 255, 255],
            reemplaza_env_rgb: false,
            usa_env_rgb: false,
            reemplaza_env_alpha: false,
            usa_env_alpha: false,
            textura_habilitada: false,
            scale_s: 0xFFFF,
            scale_t: 0xFFFF,
            tile_flags: 0,
            combine_flags: 0,
            textura: None,
            luz: None,
        }
    }
}

/// Clave de deduplicación de un vértice emitido: geometría cruda más estado de material vigente.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ClaveVertice {
    bytes: [u8; 16],
    iluminado: bool,
    luz: Option<String>,
    textura: Option<String>,
    tex_off: u32,
    tex_flags: u16,
}

/// Compilador de display lists a mallas.
pub struct MeshCompiler;

impl MeshCompiler {
    /// Compila todas las display lists de un fichero de modelo.
    ///
    /// Devuelve una malla por cada `Gfx[]` que emita al menos un triángulo. Las display lists
    /// que solo cambian estado —hay muchas— no producen malla y no son un error.
    #[must_use]
    pub fn parse_content(src: &str) -> Vec<CompiledMesh> {
        Self::parse_content_con_raices(src, &HashSet::new())
    }

    /// Igual, pero forzando como raíces unos nombres dados desde fuera.
    ///
    /// # Qué es una raíz, de verdad
    ///
    /// La primera definición fue «una display list a la que no llama ninguna otra», que es un
    /// buen sustituto y no es la definición. Una raíz es **un punto de entrada**: algo que la
    /// dibuja desde fuera del grafo de llamadas. Y ese algo son los geo layouts.
    ///
    /// Hay 17 display lists que un geo layout referencia **y además** llama otra lista. Con el
    /// sustituto no eran raíz, así que no producían malla y el modelo que las usaba se quedaba
    /// sin esa pieza. Pasándolas aquí, se compilan también por su cuenta.
    ///
    /// Que su geometría salga dos veces —suelta y dentro de quien la llama— no es un fallo: el
    /// juego la dibuja de las dos maneras.
    #[must_use]
    pub fn parse_content_con_raices(src: &str, extra: &HashSet<String>) -> Vec<CompiledMesh> {
        let arrays = Self::parse_vertex_arrays(src);
        Self::parse_display_lists(src, &arrays, extra)
    }

    /// Extrae todos los `Vtx[]` del fichero, indexados por nombre.
    ///
    /// El formato de cada entrada es `{{{x, y, z}, flag, {u, v}, {r, g, b, a}}}`. Se parsea
    /// por números y no por estructura: las llaves anidadas varían entre ficheros y contar
    /// enteros con signo es robusto frente a eso.
    #[must_use]
    pub fn parse_vertex_arrays(src: &str) -> HashMap<String, Vec<Vertex>> {
        let mut fuera = HashMap::new();

        for (inicio, _) in src.match_indices("Vtx ") {
            let resto = &src[inicio..];
            let Some(nombre) = Self::nombre_de_array(resto, "Vtx ") else {
                continue;
            };
            let Some(cuerpo) = Self::cuerpo_del_array(resto) else {
                continue;
            };

            let mut verts = Vec::new();
            for linea in cuerpo.lines() {
                let n = Self::enteros(linea);
                // Nueve números por vértice: 3 de posición, el flag, 2 de textura y 4 de color.
                if n.len() >= 10 {
                    verts.push(Vertex {
                        pos: [n[0] as i16, n[1] as i16, n[2] as i16],
                        uv: [n[4] as i16, n[5] as i16],
                        color: [n[6] as u8, n[7] as u8, n[8] as u8, n[9] as u8],
                        light: Vertex::SIN_LUZ,
                    });
                }
            }

            if !verts.is_empty() {
                fuera.insert(nombre, verts);
            }
        }

        fuera
    }

    /// Compila una malla por cada raíz, ejecutando las llamadas anidadas en su sitio.
    ///
    /// # Una malla por raíz, y no una por display list
    ///
    /// La tentación es compilar cada `Gfx[]` por separado y quedarse con una malla por lista:
    /// sale más ordenado y no duplica nada. **Y es incorrecto**, por dos motivos que solo se
    /// ven leyendo el microcódigo:
    ///
    /// 1. Hay 34 display lists que emiten triángulos **sin cargar ni un vértice**: dibujan con
    ///    los que dejó cargados quien las llamó. Como se las llama desde 64 sitios distintos,
    ///    la misma lista produce geometría distinta según el padre. Compilarla una vez y
    ///    reutilizar el resultado se inventa un modelo y pierde los otros.
    /// 2. Y al revés: hay padres que llaman a una hija **para que cargue vértices** y dibujan
    ///    con ellos al volver. Compilando el padre sin ejecutar la llamada, esos triángulos
    ///    apuntan a una caché vacía y se descartan.
    ///
    /// Las dos cosas tienen la misma causa: en el RSP no hay nada que se guarde ni se restaure
    /// —la pila de display lists solo lleva la dirección de retorno—, así que una lista solo
    /// significa algo dentro del recorrido que la alcanza.
    ///
    /// El precio es duplicar la geometría de las listas compartidas. Se paga: es lo que el
    /// hardware hace, y una geometría duplicada se ve rara solo en el tamaño del blob, mientras
    /// que una perdida se ve como un agujero en el mundo.
    fn parse_display_lists(
        src: &str,
        arrays: &HashMap<String, Vec<Vertex>>,
        extra: &HashSet<String>,
    ) -> Vec<CompiledMesh> {
        let listas = Self::cuerpos_de_listas(src);
        let mapa: HashMap<&str, &str> = listas.iter().map(|(n, c)| (n.as_str(), *c)).collect();
        let llamadas = Self::destinos_llamados(&listas);

        let mut fuera = Vec::new();

        // En orden de definición: es lo que decide el índice de cada malla en el blob, y dos
        // ejecuciones del extractor tienen que dar el mismo fichero byte a byte.
        for (nombre, _) in &listas {
            if llamadas.contains(nombre) && !extra.contains(nombre) {
                continue;
            }

            let mut estado = Estado::default();
            let mut malla = CompiledMesh {
                name: nombre.clone(),
                ..CompiledMesh::default()
            };
            let mut vistos: HashMap<ClaveVertice, u16> = HashMap::new();

            Self::recorre(
                nombre,
                &mapa,
                arrays,
                &mut estado,
                &mut malla,
                &mut vistos,
                0,
            );
            malla.luz_final = estado.luz.map(|l| l.simbolo);

            if !malla.indices.is_empty() {
                fuera.push(malla);
            }
        }

        fuera
    }

    /// Todos los `Gfx[]` del fichero con su cuerpo, en orden de definición.
    fn cuerpos_de_listas(src: &str) -> Vec<(String, &str)> {
        let mut fuera = Vec::new();

        for (inicio, _) in src.match_indices("Gfx ") {
            let resto = &src[inicio..];
            let (Some(nombre), Some(cuerpo)) = (
                Self::nombre_de_array(resto, "Gfx "),
                Self::cuerpo_del_array(resto),
            ) else {
                continue;
            };
            fuera.push((nombre, cuerpo));
        }

        fuera
    }

    /// Los nombres a los que llama alguna lista.
    fn destinos_llamados(listas: &[(String, &str)]) -> HashSet<String> {
        let mut fuera = HashSet::new();

        for (_, cuerpo) in listas {
            for l in cuerpo.lines() {
                let l = l.trim();
                for m in ["gsSPDisplayList", "gsSPBranchList"] {
                    if let Some(args) = Self::llamada(l, m) {
                        fuera.insert(Self::array_y_desplazamiento(&args).0);
                    }
                }
            }
        }

        fuera
    }

    /// Ejecuta una display list, siguiendo sus llamadas y acumulando en la misma malla.
    ///
    /// # Nada se guarda y nada se restaura
    ///
    /// El estado —caché de vértices e iluminación— se pasa por referencia y sobrevive en las
    /// dos direcciones: lo que cambie una hija se lo queda el padre. La pila del RSP solo
    /// guarda la dirección de retorno; no hay copia de estado en ningún sitio.
    fn recorre(
        nombre: &str,
        listas: &HashMap<&str, &str>,
        arrays: &HashMap<String, Vec<Vertex>>,
        estado: &mut Estado,
        malla: &mut CompiledMesh,
        vistos: &mut HashMap<ClaveVertice, u16>,
        hondura: usize,
    ) {
        let Some(cuerpo) = listas.get(nombre).copied() else {
            return;
        };

        for linea in cuerpo.lines() {
            let l = linea.trim();
            Self::aplica_modo(l, estado);
            Self::aplica_textura(l, estado);
            Self::aplica_luz(l, estado);

            if let Some(args) = Self::llamada(l, "gsSPVertex") {
                Self::carga_vertices(&args, arrays, &mut estado.cache);
            } else if let Some(args) = Self::llamada(l, "gsSP2Triangles") {
                let n = Self::enteros(&args);
                if n.len() >= 8 {
                    Self::emite(estado, malla, vistos, n[0], n[1], n[2]);
                    Self::emite(estado, malla, vistos, n[4], n[5], n[6]);
                }
            } else if let Some(args) = Self::llamada(l, "gsSP1Triangle") {
                let n = Self::enteros(&args);
                if n.len() >= 3 {
                    Self::emite(estado, malla, vistos, n[0], n[1], n[2]);
                }
            } else if let Some(args) = Self::llamada(l, "gsSPBranchList") {
                // Salto sin retorno: lo que venga detrás en esta lista es inalcanzable.
                let destino = Self::array_y_desplazamiento(&args).0;
                if hondura < PILA_DL {
                    Self::recorre(&destino, listas, arrays, estado, malla, vistos, hondura + 1);
                }
                return;
            } else if let Some(args) = Self::llamada(l, "gsSPDisplayList") {
                // **Pasada la pila, el RSP DESCARTA la llamada y sigue con el comando
                // siguiente** — no aborta ni salta. Se replica: es la diferencia entre perder
                // una rama y perder el resto del modelo.
                if hondura < PILA_DL {
                    let destino = Self::array_y_desplazamiento(&args).0;
                    Self::recorre(&destino, listas, arrays, estado, malla, vistos, hondura + 1);
                }
            }
            // Todo lo demás cambia estado de render, no geometría. Se ignora a propósito.

            // La textura se anota con el mismo criterio: la que estuviera puesta cuando se emitió
            // geometría.
            if !malla.indices.is_empty() && malla.textura.is_none() {
                malla.textura = estado.textura.clone();
            }

            // La luz, con el mismo criterio: la que estuviera cargada al emitir geometría.
            if !malla.indices.is_empty() && malla.luz.is_none() {
                malla.luz = estado.luz.clone();
            }
        }
    }

    /// Las definiciones `static const Lights1 X = gdSPDefLights1(...)` de un fichero.
    ///
    /// Se parsea aparte de las display lists porque son datos y no comandos: viven al principio
    /// del fichero y nadie las «ejecuta».
    #[must_use]
    pub fn luces_de(src: &str) -> Vec<(String, DefinicionLuz)> {
        let mut fuera = Vec::new();

        for (i, _) in src.match_indices("Lights1 ") {
            let resto = &src[i + "Lights1 ".len()..];

            let Some(igual) = resto.find('=') else {
                continue;
            };
            let nombre = resto[..igual].trim();
            if nombre.is_empty() || nombre.contains(char::is_whitespace) {
                continue;
            }

            let tras = &resto[igual..];
            let Some(abre) = tras.find("gdSPDefLights1(") else {
                continue;
            };
            let dentro = &tras[abre + "gdSPDefLights1(".len()..];
            let Some(cierra) = dentro.find(')') else {
                continue;
            };

            // Los nueve números, en hexadecimal o decimal según el fichero.
            let n: Vec<i32> = dentro[..cierra]
                .split(',')
                .filter_map(|t| {
                    let t = t.trim();
                    t.strip_prefix("0x")
                        .and_then(|h| i32::from_str_radix(h, 16).ok())
                        .or_else(|| t.parse::<i32>().ok())
                })
                .collect();

            if n.len() < 9 {
                continue;
            }

            fuera.push((
                nombre.to_string(),
                DefinicionLuz {
                    ambiente: [n[0] as u8, n[1] as u8, n[2] as u8],
                    difusa: [n[3] as u8, n[4] as u8, n[5] as u8],
                    // Con signo: ver `DefinicionLuz`.
                    direccion: [n[6] as i8, n[7] as i8, n[8] as i8],
                },
            ));
        }

        fuera
    }

    /// Aplica a `estado` una carga de luz, si la línea es una.
    ///
    /// `gsSPLight(&goomba_seg8_lights_0801AD30.l, 1)` y su pareja `.a` cargan las dos mitades del
    /// mismo `Lights1`, así que se guarda el símbolo sin el sufijo y la segunda llamada no aporta
    /// nada nuevo. Son 2.918 cargas en el juego sobre 1.090 definiciones.
    fn aplica_luz(l: &str, estado: &mut Estado) {
        let Some(args) = Self::llamada(l, "gsSPLight") else {
            return;
        };
        let Some(primero) = args.split(',').next() else {
            return;
        };

        let simbolo = primero
            .trim()
            .trim_start_matches('&')
            .split('.')
            .next()
            .unwrap_or("")
            .trim();

        if !simbolo.is_empty() {
            estado.luz = Some(LuzActiva {
                simbolo: simbolo.to_string(),
            });
        }
    }

    /// Aplica a `estado` un cambio de estado de textura, si la línea es uno.
    ///
    /// Tres comandos y cada uno trae una parte:
    ///
    /// - `gsDPSetTextureImage(fmt, siz, _, simbolo)` dice **cuál** es la textura y en qué formato.
    /// - `gsDPSetTileSize(_, _, _, (W-1)<<f, (H-1)<<f)` dice **cuánto mide**. Casi siempre viene
    ///   con la resta escrita —1.392 de las 1.393 del juego—, así que se lee el número de antes;
    ///   la que trae el valor ya calculado se deshace dividiendo por cuatro y sumando uno.
    /// - `gsDPLoadBlock(_, _, _, W*H-1, _)` da el número de texeles, que sirve de reserva cuando
    ///   no hay `SetTileSize`.
    ///
    /// De los 2.229 vínculos del juego, 2.118 son RGBA de 16 bits, 110 IA de 16 y uno IA de 8.
    fn aplica_textura(l: &str, estado: &mut Estado) {
        if let Some(args) = Self::llamada(l, "gsDPSetEnvColor") {
            let p: Vec<&str> = args.split(',').map(str::trim).collect();
            if p.len() >= 4 {
                estado.env_color = [
                    Self::entero_u16(p[0]).unwrap_or(255).min(255) as u8,
                    Self::entero_u16(p[1]).unwrap_or(255).min(255) as u8,
                    Self::entero_u16(p[2]).unwrap_or(255).min(255) as u8,
                    Self::entero_u16(p[3]).unwrap_or(255).min(255) as u8,
                ];
            }
            return;
        }

        if let Some(args) = Self::llamada(l, "gsDPSetCombineMode") {
            if let Some(primero) = args.split(',').next() {
                let p = primero.trim();
                estado.combine_flags = if p.contains("BLENDRGB") {
                    rm64_assets::tex_flags::BLEND_SHADE
                } else if p.contains("DECAL") {
                    rm64_assets::tex_flags::DECAL
                } else {
                    0
                };
                estado.reemplaza_env_rgb = p == "G_CC_FADEA";
                estado.usa_env_rgb = p == "G_CC_FADE";
                estado.reemplaza_env_alpha =
                    (p.ends_with("FADE") || p.ends_with("FADEA")) && p != "G_CC_FADE";
                estado.usa_env_alpha = p == "G_CC_FADE";
            }
            if let Some(t) = estado.textura.as_mut() {
                t.flags = estado.tile_flags | estado.combine_flags;
            }
            return;
        }

        if let Some(args) = Self::llamada(l, "gsDPLoadTextureBlock")
            .or_else(|| Self::llamada(l, "gsDPLoadTextureBlock_4b"))
        {
            let es_4b = l.trim_start().starts_with("gsDPLoadTextureBlock_4b");
            let p: Vec<&str> = args.split(',').map(str::trim).collect();
            // `gsDPLoadTextureBlock(timg, fmt, siz, width, height, pal, cms, cmt, ...)`
            // `gsDPLoadTextureBlock_4b(timg, fmt, width, height, pal, cms, cmt, ...)`
            let min_args = if es_4b { 7 } else { 8 };
            if p.len() >= min_args {
                let (simbolo, byte_offset) = Self::simbolo_y_desplazamiento_tex(p[0]);
                let formato = p[1].trim_start_matches("G_IM_FMT_").to_string();
                let (bits, w_idx, h_idx, cms_idx, cmt_idx) = if es_4b {
                    ("4b".to_string(), 2, 3, 5, 6)
                } else {
                    (p[2].trim_start_matches("G_IM_SIZ_").to_string(), 3, 4, 6, 7)
                };
                let ancho = Self::entero_u16(p[w_idx]).unwrap_or(0);
                let alto = Self::entero_u16(p[h_idx]).unwrap_or(0);
                let mut f = 0_u16;
                if p[cms_idx].contains("G_TX_CLAMP") {
                    f |= rm64_assets::tex_flags::CLAMP_S;
                } else if p[cms_idx].contains("G_TX_MIRROR")
                    && !p[cms_idx].contains("G_TX_NOMIRROR")
                {
                    f |= rm64_assets::tex_flags::MIRROR_S;
                }
                if p[cmt_idx].contains("G_TX_CLAMP") {
                    f |= rm64_assets::tex_flags::CLAMP_T;
                } else if p[cmt_idx].contains("G_TX_MIRROR")
                    && !p[cmt_idx].contains("G_TX_NOMIRROR")
                {
                    f |= rm64_assets::tex_flags::MIRROR_T;
                }
                estado.tile_flags = f;
                estado.textura_habilitada = true;
                estado.textura = Some(TexturaActiva {
                    simbolo,
                    formato,
                    bits,
                    ancho,
                    alto,
                    byte_offset,
                    flags: estado.tile_flags | estado.combine_flags,
                });
            }
            return;
        }

        if let Some(args) = Self::llamada(l, "gsSPTexture") {
            let p: Vec<&str> = args.split(',').map(str::trim).collect();
            if let Some(s) = p.first().and_then(|v| Self::entero_u16(v)) {
                estado.scale_s = s;
            }
            if let Some(t) = p.get(1).and_then(|v| Self::entero_u16(v)) {
                estado.scale_t = t;
            }
            if let Some(&ultimo) = p.last() {
                estado.textura_habilitada = ultimo != "G_OFF" && ultimo != "0";
            }
            return;
        }

        if let Some(args) = Self::llamada(l, "gsDPSetTile") {
            let p: Vec<&str> = args.split(',').map(str::trim).collect();
            // `G_TX_RENDERTILE` (0) fija los modos de repetición reales; `G_TX_LOADTILE` (7) es
            // solo para transferencia DMA a TMEM. En `gbi.h`, arg[6] es `cmt` (V) y arg[9] `cms` (U).
            if p.len() >= 10 && (p[4] == "G_TX_RENDERTILE" || p[4] == "0") {
                let mut f = 0_u16;
                if p[9].contains("G_TX_CLAMP") {
                    f |= rm64_assets::tex_flags::CLAMP_S;
                } else if p[9].contains("G_TX_MIRROR") && !p[9].contains("G_TX_NOMIRROR") {
                    f |= rm64_assets::tex_flags::MIRROR_S;
                }
                if p[6].contains("G_TX_CLAMP") {
                    f |= rm64_assets::tex_flags::CLAMP_T;
                } else if p[6].contains("G_TX_MIRROR") && !p[6].contains("G_TX_NOMIRROR") {
                    f |= rm64_assets::tex_flags::MIRROR_T;
                }
                estado.tile_flags = f;
                if let Some(t) = estado.textura.as_mut() {
                    t.flags = estado.tile_flags | estado.combine_flags;
                }
            }
            return;
        }

        if let Some(args) = Self::llamada(l, "gsDPSetTextureImage") {
            let p: Vec<&str> = args.split(',').map(str::trim).collect();
            if p.len() >= 4 {
                let (simbolo, byte_offset) =
                    Self::simbolo_y_desplazamiento_tex(p[3].trim_end_matches(')'));
                estado.textura_habilitada = true;
                estado.textura = Some(TexturaActiva {
                    simbolo,
                    formato: p[0].trim_start_matches("G_IM_FMT_").to_string(),
                    bits: p[1].trim_start_matches("G_IM_SIZ_").to_string(),
                    ancho: 0,
                    alto: 0,
                    byte_offset,
                    flags: estado.tile_flags | estado.combine_flags,
                });
            }
            return;
        }

        // Las dos que dan tamaño solo valen si ya hay una textura puesta: sin ella no hay a quién
        // atribuírselo, y guardarlo «para la siguiente» daría el tamaño de otra.
        let Some(t) = estado.textura.as_mut() else {
            return;
        };

        if let Some(args) = Self::llamada(l, "gsDPSetTileSize") {
            if let Some((w, h)) = Self::tamano_de_tile(&args) {
                t.ancho = w;
                t.alto = h;
            }
        } else if let Some(args) = Self::llamada(l, "gsDPLoadBlock") {
            if t.ancho == 0 {
                if let Some((w, h)) = Self::tamano_de_bloque(&args) {
                    t.ancho = w;
                    t.alto = h;
                }
            }
        }
    }

    /// Parsea un entero `u16` en decimal o hexadecimal (`0xFFFF`, `0x8000`).
    fn entero_u16(s: &str) -> Option<u16> {
        let s = s.trim();
        s.strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .and_then(|h| u16::from_str_radix(h, 16).ok())
            .or_else(|| s.parse::<u16>().ok())
    }

    /// El tamaño que declara un `gsDPSetTileSize`.
    fn tamano_de_tile(args: &str) -> Option<(u16, u16)> {
        let p: Vec<&str> = args.split(',').map(str::trim).collect();
        if p.len() < 5 {
            return None;
        }

        let lee = |campo: &str| -> Option<u16> {
            // Forma escrita: `(32 - 1) << G_TEXTURE_IMAGE_FRAC`.
            if let Some((antes, _)) = campo.split_once('-') {
                return antes.trim_start_matches('(').trim().parse::<u16>().ok();
            }
            // Forma ya calculada: `124` es `(32-1) << 2`.
            let n = campo.trim_end_matches(')').trim().parse::<u32>().ok()?;
            u16::try_from(n / 4 + 1).ok()
        };

        Some((lee(p[3])?, lee(p[4])?))
    }

    /// El tamaño que se deduce de un `gsDPLoadBlock(_, _, _, W * H - 1, CALC_DXT(W, _))`.
    ///
    /// El producto solo dice cuántos texels se cargan: en ocho modelos viene al revés (`16 * 32`
    /// para una imagen de 32x16). El ancho de verdad es el de `CALC_DXT`.
    fn tamano_de_bloque(args: &str) -> Option<(u16, u16)> {
        let p: Vec<&str> = args.split(',').map(str::trim).collect();
        let campo = p.get(3)?;
        let (mul, _) = campo.split_once('-')?;
        let (a, b) = mul.split_once('*')?;
        let (a, b): (u16, u16) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
        let ancho = p
            .get(4)
            .and_then(|d| d.strip_prefix("CALC_DXT("))
            .and_then(|d| d.trim_end_matches(')').trim().parse::<u16>().ok())
            .filter(|w| *w > 0)
            .unwrap_or(a);
        let texels = u32::from(a) * u32::from(b);
        Some((ancho, u16::try_from(texels / u32::from(ancho)).ok()?))
    }

    /// Aplica a `estado` un cambio de modo de geometría, si la línea es uno.
    ///
    /// Hay tres formas de tocar el mismo bit y las tres aparecen en la referencia. Mirar solo
    /// por prefijo confundiría `gsSPGeometryMode` con `gsSPSetGeometryMode`.
    fn aplica_modo(l: &str, estado: &mut Estado) {
        if let Some(args) = Self::llamada(l, "gsSPGeometryMode") {
            // La forma de dos argumentos: primero lo que apaga, después lo que enciende.
            if let Some((apaga, enciende)) = args.split_once(',') {
                if apaga.contains("G_LIGHTING") {
                    estado.iluminando = false;
                    estado.luz_apagada_explicita = true;
                }
                if enciende.contains("G_LIGHTING") {
                    estado.iluminando = true;
                    estado.luz_apagada_explicita = false;
                }
                if apaga.contains("G_CULL_BACK") {
                    estado.cull_back = false;
                }
                if enciende.contains("G_CULL_BACK") {
                    estado.cull_back = true;
                }
                if apaga.contains("G_TEXTURE_GEN") {
                    estado.tex_gen = false;
                }
                if enciende.contains("G_TEXTURE_GEN") {
                    estado.tex_gen = true;
                }
            }
        } else if let Some(args) = Self::llamada(l, "gsSPSetGeometryMode") {
            if args.contains("G_LIGHTING") {
                estado.iluminando = true;
                estado.luz_apagada_explicita = false;
            }
            if args.contains("G_CULL_BACK") {
                estado.cull_back = true;
            }
            if args.contains("G_TEXTURE_GEN") {
                estado.tex_gen = true;
            }
        } else if let Some(args) = Self::llamada(l, "gsSPClearGeometryMode") {
            if args.contains("G_LIGHTING") {
                estado.iluminando = false;
                estado.luz_apagada_explicita = true;
            }
            if args.contains("G_CULL_BACK") {
                estado.cull_back = false;
            }
            if args.contains("G_TEXTURE_GEN") {
                estado.tex_gen = false;
            }
        }
    }

    /// `gsSPVertex(array, n, v0)`: carga `n` vértices en la caché a partir de `v0`.
    ///
    /// El primer argumento puede llevar un desplazamiento (`array + 8`), que es cómo la
    /// referencia carga la segunda mitad de un array grande.
    fn carga_vertices(
        args: &str,
        arrays: &HashMap<String, Vec<Vertex>>,
        cache: &mut [Option<Vertex>; CACHE],
    ) {
        let partes: Vec<&str> = args.split(',').collect();
        if partes.len() < 3 {
            return;
        }

        let (nombre, desplaza) = Self::array_y_desplazamiento(partes[0]);
        let Some(verts) = arrays.get(&nombre) else {
            return;
        };

        let cuantos = partes[1].trim().parse::<usize>().unwrap_or(0);
        let destino = partes[2].trim().parse::<usize>().unwrap_or(0);

        for i in 0..cuantos {
            let origen = desplaza + i;
            let slot = destino + i;
            if slot < CACHE {
                cache[slot] = verts.get(origen).copied();
            }
        }
    }

    /// Mete un triángulo en la malla, reutilizando vértices ya emitidos con el mismo material.
    fn emite(
        estado: &Estado,
        malla: &mut CompiledMesh,
        vistos: &mut HashMap<ClaveVertice, u16>,
        a: i64,
        b: i64,
        c: i64,
    ) {
        let mut idx = [0_u16; 3];
        let iluminado = estado.iluminando || estado.luz.is_some();
        let luz_sim = estado.luz.as_ref().map(|l| l.simbolo.clone());
        let tex_activa = if estado.textura_habilitada {
            estado.textura.clone()
        } else {
            None
        };

        for (k, &i) in [a, b, c].iter().enumerate() {
            let Ok(i) = usize::try_from(i) else {
                return;
            };
            // Un índice fuera de la caché, o un hueco sin cargar, significa que la display list
            // no se entendió. Se descarta el triángulo entero: media cara es peor que ninguna.
            let Some(Some(v)) = estado.cache.get(i) else {
                return;
            };

            let mut vert = *v;
            if tex_activa.is_some() {
                if estado.tex_gen {
                    // `G_TEXTURE_GEN` (`gbi.h`): el RSP proyecta la normal `(nx, ny)` en `[-128..127]`
                    // a coordenadas esféricas S10.5 escaladas por `(scale_s, scale_t)` (`0x07C0` en
                    // `MODEL_STAR` -> `0..992` = `0..31` téxeles del reflejo dorado `star_surface`).
                    let nx = i32::from(vert.color[0] as i8);
                    let ny = i32::from(vert.color[1] as i8);
                    let ss = if estado.scale_s == 0 {
                        0x07C0_i32
                    } else {
                        i32::from(estado.scale_s)
                    };
                    let st = if estado.scale_t == 0 {
                        0x07C0_i32
                    } else {
                        i32::from(estado.scale_t)
                    };
                    let u_max = (ss >> 1).clamp(32, 4096);
                    let v_max = (st >> 1).clamp(32, 4096);
                    vert.uv[0] = (((nx + 128).clamp(0, 255) * u_max) >> 8) as i16;
                    vert.uv[1] = (((128 - ny).clamp(0, 255) * v_max) >> 8) as i16;
                } else {
                    if estado.scale_s != 0xFFFF && estado.scale_s != 0 {
                        vert.uv[0] =
                            ((i32::from(vert.uv[0]) * i32::from(estado.scale_s)) >> 16) as i16;
                    }
                    if estado.scale_t != 0xFFFF && estado.scale_t != 0 {
                        vert.uv[1] =
                            ((i32::from(vert.uv[1]) * i32::from(estado.scale_t)) >> 16) as i16;
                    }
                }
            }
            if estado.reemplaza_env_rgb {
                vert.color[0] = estado.env_color[0];
                vert.color[1] = estado.env_color[1];
                vert.color[2] = estado.env_color[2];
            } else if !iluminado && estado.usa_env_rgb {
                vert.color[0] =
                    ((u16::from(vert.color[0]) * u16::from(estado.env_color[0])) / 255) as u8;
                vert.color[1] =
                    ((u16::from(vert.color[1]) * u16::from(estado.env_color[1])) / 255) as u8;
                vert.color[2] =
                    ((u16::from(vert.color[2]) * u16::from(estado.env_color[2])) / 255) as u8;
            }
            if estado.reemplaza_env_alpha {
                vert.color[3] = estado.env_color[3];
            } else if estado.usa_env_alpha {
                vert.color[3] =
                    ((u16::from(vert.color[3]) * u16::from(estado.env_color[3])) / 255) as u8;
            }
            let tex_flags = tex_activa.as_ref().map_or(0, |t| t.flags);
            let tex_off = tex_activa.as_ref().map_or(0, |t| t.byte_offset);

            let clave = ClaveVertice {
                bytes: Self::clave(&vert),
                iluminado,
                luz: luz_sim.clone(),
                textura: tex_activa.as_ref().map(|t| t.simbolo.clone()),
                tex_off,
                tex_flags,
            };
            let n = vistos.len();
            let entrada = *vistos.entry(clave).or_insert_with(|| {
                malla.vertices.push(vert);
                malla.meta_vertices.push(MetaVertice {
                    iluminado,
                    luz_apagada_explicita: estado.luz_apagada_explicita,
                    luz: luz_sim.clone(),
                    textura: tex_activa.clone(),
                });
                u16::try_from(n).unwrap_or(u16::MAX)
            });
            idx[k] = entrada;
        }

        if !estado.cull_back {
            malla.two_sided = true;
        }
        if iluminado {
            malla.normals = true;
        }
        malla.indices.extend_from_slice(&idx);
    }

    /// Los dieciséis bytes de un vértice, para poder usarlo como clave.
    fn clave(v: &Vertex) -> [u8; 16] {
        let mut k = [0_u8; 16];
        for (i, b) in v.pos.iter().enumerate() {
            k[i * 2..i * 2 + 2].copy_from_slice(&b.to_le_bytes());
        }
        k[6..8].copy_from_slice(&v.uv[0].to_le_bytes());
        k[8..10].copy_from_slice(&v.uv[1].to_le_bytes());
        k[10..14].copy_from_slice(&v.color);
        k
    }

    /// Separa `nombre + 8` en `("nombre", 8)`.
    fn array_y_desplazamiento(s: &str) -> (String, usize) {
        let s = s.trim();
        if let Some((n, d)) = s.split_once('+') {
            (n.trim().to_string(), d.trim().parse::<usize>().unwrap_or(0))
        } else {
            (s.to_string(), 0)
        }
    }

    /// Limpia casts C (`(u8*)`, `(const u8 *)`) y desplazamientos (`+ 0x1000`) de un símbolo de textura.
    fn simbolo_y_desplazamiento_tex(raw: &str) -> (String, u32) {
        let mut s = raw.trim();
        if s.starts_with('(') {
            if let Some(close) = s.find(')') {
                let cast = &s[1..close];
                if cast.contains('*') || cast.contains("u8") || cast.contains("Texture") {
                    s = s[close + 1..].trim();
                }
            }
        }
        let (sym_part, off) = if let Some((lhs, rhs)) = s.split_once('+') {
            let r = rhs.trim().trim_end_matches(')').trim();
            let parsed = r
                .strip_prefix("0x")
                .or_else(|| r.strip_prefix("0X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| r.parse::<u32>().ok())
                .unwrap_or(0);
            (lhs.trim(), parsed)
        } else {
            (s, 0)
        };
        let sym = sym_part
            .trim_matches(|c| c == '(' || c == ')' || c == '&')
            .trim()
            .to_string();
        (sym, off)
    }

    /// Si la línea es una llamada a `macro`, devuelve sus argumentos.
    fn llamada(linea: &str, macro_: &str) -> Option<String> {
        let resto = linea.strip_prefix(macro_)?;
        let resto = resto.trim_start();
        let dentro = resto.strip_prefix('(')?;
        let fin = dentro.rfind(')')?;
        Some(dentro[..fin].to_string())
    }

    /// El nombre de un array a partir de `Vtx nombre[]` o `Gfx nombre[]`.
    pub(crate) fn nombre_de_array(s: &str, tipo: &str) -> Option<String> {
        let resto = s.strip_prefix(tipo)?;
        let fin = resto.find('[')?;
        let nombre = resto[..fin].trim();
        if nombre.is_empty() || nombre.contains(|c: char| c.is_whitespace()) {
            None
        } else {
            Some(nombre.to_string())
        }
    }

    /// El cuerpo entre las llaves exteriores del array.
    pub(crate) fn cuerpo_del_array(s: &str) -> Option<&str> {
        let abre = s.find('{')?;
        let mut nivel = 0_i32;
        for (i, c) in s[abre..].char_indices() {
            match c {
                '{' => nivel += 1,
                '}' => {
                    nivel -= 1;
                    if nivel == 0 {
                        return Some(&s[abre + 1..abre + i]);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Todos los enteros con signo de una línea, en orden.
    ///
    /// Acepta decimal y hexadecimal, que es como la referencia escribe los colores.
    fn enteros(linea: &str) -> Vec<i64> {
        let mut fuera = Vec::new();
        let b: Vec<char> = linea.chars().collect();
        let mut i = 0;

        while i < b.len() {
            // Hexadecimal.
            if b[i] == '0' && i + 1 < b.len() && (b[i + 1] == 'x' || b[i + 1] == 'X') {
                let inicio = i + 2;
                let mut j = inicio;
                while j < b.len() && b[j].is_ascii_hexdigit() {
                    j += 1;
                }
                if j > inicio {
                    let s: String = b[inicio..j].iter().collect();
                    if let Ok(v) = i64::from_str_radix(&s, 16) {
                        fuera.push(v);
                    }
                }
                i = j;
                continue;
            }

            if b[i].is_ascii_digit()
                || (b[i] == '-' && i + 1 < b.len() && b[i + 1].is_ascii_digit())
            {
                let inicio = i;
                let mut j = if b[i] == '-' { i + 1 } else { i };
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                let s: String = b[inicio..j].iter().collect();
                if let Ok(v) = s.parse::<i64>() {
                    fuera.push(v);
                }
                i = j;
                continue;
            }

            i += 1;
        }

        fuera
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un modelo mínimo con la forma exacta que tienen los de la referencia.
    const FUENTE: &str = r"
static const Vtx prueba_vertex_1[] = {
    {{{  3784,  -1330,    590}, 0, {     0,    906}, {0x70, 0x70, 0x8a, 0xff}}},
    {{{  5019,  -1330,    140}, 0, {     0,  -5654}, {0x70, 0x70, 0x8a, 0xff}}},
    {{{  4897,   -972,   -194}, 0, {  3294,  -5652}, {0x70, 0x70, 0x8a, 0xff}}},
    {{{  3662,   -972,    254}, 0, {  3294,    906}, {0x70, 0x70, 0x8a, 0xff}}},
};

const Gfx prueba_dl[] = {
    gsSPSetGeometryMode(G_LIGHTING),
    gsSPVertex(prueba_vertex_1, 4, 0),
    gsSP2Triangles( 0,  1,  2, 0x0,  0,  2,  3, 0x0),
    gsSPEndDisplayList(),
};
";

    /// **Los vértices salen con sus nueve números en su sitio.**
    #[test]
    fn los_vertices_se_parsean_enteros() {
        let arrays = MeshCompiler::parse_vertex_arrays(FUENTE);
        let v = arrays.get("prueba_vertex_1").expect("está");

        assert_eq!(v.len(), 4);
        assert_eq!(v[0].pos, [3784, -1330, 590]);
        assert_eq!(v[0].uv, [0, 906]);
        assert_eq!(v[0].color, [0x70, 0x70, 0x8a, 0xff]);
        assert_eq!(
            v[1].pos,
            [5019, -1330, 140],
            "el negativo del medio no rompe"
        );
    }

    /// **Dos triángulos que comparten dos vértices se emiten con cuatro, no con seis.**
    ///
    /// Es la razón de deduplicar: sin ello el blob crecería por tres, y la geometría de SM64
    /// reutiliza casi todos los vértices.
    #[test]
    fn los_vertices_compartidos_no_se_repiten() {
        let mallas = MeshCompiler::parse_content(FUENTE);
        assert_eq!(mallas.len(), 1);

        let m = &mallas[0];
        assert_eq!(m.name, "prueba_dl");
        assert_eq!(m.triangles(), 2);
        assert_eq!(m.vertices.len(), 4, "cuatro vértices, no seis");
        assert_eq!(m.indices, vec![0, 1, 2, 0, 2, 3]);
    }

    /// **Las display lists que no emiten geometría no producen malla.**
    ///
    /// Hay muchas: solo cambian modos de render. Emitir mallas vacías llenaría el blob de
    /// entradas que nadie puede dibujar.
    #[test]
    fn una_lista_sin_triangulos_no_da_malla() {
        let src = r"
const Gfx solo_estado[] = {
    gsDPPipeSync(),
    gsSPSetGeometryMode(G_LIGHTING),
    gsSPEndDisplayList(),
};
";
        assert!(MeshCompiler::parse_content(src).is_empty());
    }

    /// **`gsSPVertex` con desplazamiento carga desde donde toca.**
    #[test]
    fn el_desplazamiento_del_array_se_respeta() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0x11, 0x11, 0x11, 0xff}}},
    {{{ 1, 1, 1}, 0, {0, 0}, {0x22, 0x22, 0x22, 0xff}}},
    {{{ 2, 2, 2}, 0, {0, 0}, {0x33, 0x33, 0x33, 0xff}}},
    {{{ 3, 3, 3}, 0, {0, 0}, {0x44, 0x44, 0x44, 0xff}}},
};
const Gfx dl[] = {
    gsSPVertex(v + 1, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
";
        let m = &MeshCompiler::parse_content(src)[0];
        assert_eq!(m.vertices.len(), 3);
        assert_eq!(m.vertices[0].pos, [1, 1, 1], "empieza en el segundo");
        assert_eq!(m.vertices[2].pos, [3, 3, 3]);
    }

    /// **Un triángulo que referencia un hueco sin cargar se descarta entero.**
    ///
    /// Media cara es peor que ninguna: se vería como un agujero con forma de triángulo en
    /// medio del mundo, y nadie sabría de dónde vino.
    #[test]
    fn un_indice_sin_cargar_descarta_el_triangulo() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 1, 1, 1}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx dl[] = {
    gsSPVertex(v, 2, 0),
    gsSP1Triangle( 0,  1,  9, 0x0),
    gsSPEndDisplayList(),
};
";
        assert!(
            MeshCompiler::parse_content(src).is_empty(),
            "sin triángulos válidos no hay malla"
        );
    }

    /// **Una segunda carga de vértices reemplaza la caché y los índices vuelven a empezar.**
    ///
    /// Es el patrón normal de la referencia: cada `gsSPVertex` recarga y los triángulos que
    /// siguen indexan las posiciones nuevas.
    #[test]
    fn una_recarga_cambia_a_que_apuntan_los_indices() {
        let src = r"
static const Vtx a[] = {
    {{{ 10, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 11, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 12, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
static const Vtx b[] = {
    {{{ 20, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 21, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 22, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx dl[] = {
    gsSPVertex(a, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPVertex(b, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
";
        let m = &MeshCompiler::parse_content(src)[0];
        assert_eq!(m.triangles(), 2);
        assert_eq!(m.vertices.len(), 6, "los seis son distintos");
        assert_eq!(
            m.vertices[3].pos,
            [20, 0, 0],
            "el segundo triángulo usa `b`"
        );
    }

    /// **Una malla dibujada con iluminación queda marcada, y sin ella no.**
    ///
    /// Es lo que impide leer una normal como si fuera un color: no da un color aproximado, da
    /// basura plausible.
    #[test]
    fn la_iluminacion_marca_la_malla() {
        let cuerpo = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
};
";

        let con_luz = format!(
            "{cuerpo}
const Gfx dl[] = {{
    gsSPSetGeometryMode(G_LIGHTING | G_SHADING_SMOOTH),
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
}};
"
        );
        assert!(MeshCompiler::parse_content(&con_luz)[0].normals);

        let sin_luz = format!(
            "{cuerpo}
const Gfx dl[] = {{
    gsSPClearGeometryMode(G_LIGHTING),
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
}};
"
        );
        assert!(!MeshCompiler::parse_content(&sin_luz)[0].normals);

        // Y sin mencionar el bit, se asume apagado: es el caso mayoritario de la geometría de
        // nivel, que va pintada con color de vértice.
        let sin_mencion = format!(
            "{cuerpo}
const Gfx dl[] = {{
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
}};
"
        );
        assert!(!MeshCompiler::parse_content(&sin_mencion)[0].normals);
    }

    /// **La forma de dos argumentos del modo de geometría también se sigue.**
    ///
    /// `gsSPGeometryMode(apaga, enciende)` es la que usan los actores, y mirarla solo por
    /// prefijo la confundiría con `gsSPSetGeometryMode`.
    #[test]
    fn el_modo_de_dos_argumentos_tambien_cuenta() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
};
const Gfx dl[] = {
    gsSPGeometryMode(G_FOG, G_LIGHTING),
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
};
";
        assert!(MeshCompiler::parse_content(src)[0].normals);
    }

    /// **Una hija hereda la iluminación que le puso su padre.**
    ///
    /// Es el fallo que motivó todo esto: compilando cada lista por su cuenta, la hija se
    /// compilaba sin saber que sus cuatro bytes de color eran en realidad una normal.
    #[test]
    fn la_hija_hereda_la_iluminacion_del_padre() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
};
const Gfx hija[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx padre[] = {
    gsSPSetGeometryMode(G_LIGHTING),
    gsSPDisplayList(hija),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 1, "una malla, la del recorrido desde la raíz");
        assert_eq!(
            mallas[0].name, "padre",
            "la malla lleva el nombre de la raíz"
        );
        assert_eq!(
            mallas[0].triangles(),
            1,
            "y los triángulos de la hija dentro"
        );
        assert!(
            mallas[0].normals,
            "la iluminación la puso el padre, y la hija dibuja con ella"
        );
    }

    /// **Una hija dibuja con los vértices que cargó su padre.**
    ///
    /// La caché del RSP es global: no se vacía al llamar. Compilando la hija aislada, sus
    /// triángulos apuntaban a huecos vacíos y se descartaban en silencio — que es exactamente
    /// lo que estaba pasando con veintidós triángulos del juego.
    #[test]
    fn la_hija_usa_los_vertices_del_padre() {
        let src = r"
static const Vtx v[] = {
    {{{ 7, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 8, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 9, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx hija[] = {
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx padre[] = {
    gsSPVertex(v, 3, 0),
    gsSPDisplayList(hija),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 1);
        assert_eq!(mallas[0].triangles(), 1, "el triángulo no se pierde");
        assert_eq!(mallas[0].vertices[0].pos, [7, 0, 0]);
    }

    /// **El estado que cambia una hija le queda cambiado al padre.**
    ///
    /// El RSP no tiene pila de estado de render. Restaurarlo al volver sería «más limpio» y
    /// daría otro resultado.
    #[test]
    fn el_estado_de_la_hija_se_le_queda_al_padre() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0x11, 0x22, 0x33, 0xff}}},
};
const Gfx enciende[] = {
    gsSPSetGeometryMode(G_LIGHTING),
    gsSPEndDisplayList(),
};
const Gfx despues[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx padre[] = {
    gsSPDisplayList(enciende),
    gsSPDisplayList(despues),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 1);
        assert!(
            mallas[0].normals,
            "la primera hija dejó la luz encendida para la segunda"
        );
    }

    /// **`gsSPBranchList` no vuelve: lo que hay detrás es inalcanzable.**
    #[test]
    fn un_salto_sin_retorno_no_ejecuta_lo_de_detras() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx destino[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx raiz[] = {
    gsSPVertex(v, 3, 0),
    gsSPBranchList(destino),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 1);
        assert_eq!(mallas[0].name, "raiz");
        assert_eq!(
            mallas[0].triangles(),
            1,
            "solo el del destino: el de detrás del salto es inalcanzable"
        );
    }

    /// **Un ciclo entre display lists no cuelga el extractor.**
    ///
    /// La referencia no tiene ninguno, pero un fichero mal parseado sí podría producirlo, y
    /// desbordar la pila es un fallo peor que dejarse una rama.
    #[test]
    fn un_ciclo_no_cuelga() {
        let src = r"
const Gfx a[] = {
    gsSPDisplayList(b),
    gsSPEndDisplayList(),
};
const Gfx b[] = {
    gsSPDisplayList(a),
    gsSPEndDisplayList(),
};
";
        assert!(MeshCompiler::parse_content(src).is_empty());
    }

    /// **Una lista llamada desde dos sitios se ejecuta en los dos, y eso duplica geometría.**
    ///
    /// # Es lo correcto, aunque parezca desperdicio
    ///
    /// La versión anterior de este compilador emitía una sola malla por lista compartida, que
    /// es más pequeño y está mal: hay 34 display lists en la referencia que dibujan **con los
    /// vértices que dejó cargados quien las llamó**, y se las llama desde 64 sitios. La misma
    /// lista produce geometría distinta según el padre, así que compartir el resultado se
    /// inventa un modelo y pierde los demás.
    ///
    /// El microcódigo no deja lugar a dudas: la pila de display lists guarda la dirección de
    /// retorno y nada más.
    #[test]
    fn una_lista_compartida_se_ejecuta_en_cada_llamante() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 1, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 0, 1, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx compartida[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx uno[] = {
    gsSPDisplayList(compartida),
    gsSPEndDisplayList(),
};
const Gfx otro[] = {
    gsSPDisplayList(compartida),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 2, "una malla por raíz");
        assert_eq!(mallas[0].name, "uno");
        assert_eq!(mallas[1].name, "otro");
        assert_eq!(mallas[0].triangles(), 1);
        assert_eq!(mallas[1].triangles(), 1);
    }

    /// **Una lista sin vértices propios dibuja con los del padre, y da resultados distintos.**
    ///
    /// Es el caso que tumbó el diseño anterior: la misma display list llamada desde dos padres
    /// que cargaron vértices distintos produce dos geometrías distintas. Compilarla una vez y
    /// reutilizar el resultado daba una de las dos y perdía la otra.
    #[test]
    fn la_misma_lista_da_geometria_distinta_segun_el_padre() {
        let src = r"
static const Vtx a[] = {
    {{{ 10, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 11, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 12, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
static const Vtx b[] = {
    {{{ 20, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 21, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 22, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx dibuja[] = {
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
const Gfx con_a[] = {
    gsSPVertex(a, 3, 0),
    gsSPDisplayList(dibuja),
    gsSPEndDisplayList(),
};
const Gfx con_b[] = {
    gsSPVertex(b, 3, 0),
    gsSPDisplayList(dibuja),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 2);
        assert_eq!(mallas[0].vertices[0].pos, [10, 0, 0]);
        assert_eq!(
            mallas[1].vertices[0].pos,
            [20, 0, 0],
            "no es la misma malla"
        );
    }

    /// **Un padre dibuja con los vértices que cargó su hija.**
    ///
    /// El caso inverso, y también real: `actors/door/model.inc.c` llama a una hija cuyo único
    /// cometido es cargar vértices, y dibuja con ellos al volver. Sin ejecutar la llamada, esos
    /// triángulos apuntan a una caché vacía y se pierden.
    #[test]
    fn el_padre_dibuja_con_los_vertices_de_la_hija() {
        let src = r"
static const Vtx v[] = {
    {{{ 5, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 6, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
    {{{ 7, 0, 0}, 0, {0, 0}, {0xff, 0xff, 0xff, 0xff}}},
};
const Gfx carga[] = {
    gsSPVertex(v, 3, 0),
    gsSPEndDisplayList(),
};
const Gfx padre[] = {
    gsSPDisplayList(carga),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert_eq!(mallas.len(), 1);
        assert_eq!(
            mallas[0].triangles(),
            1,
            "el triángulo del padre no se pierde"
        );
        assert_eq!(mallas[0].vertices[0].pos, [5, 0, 0]);
    }
    /// **La textura sobrevive al salto, que es como la referencia la pone.**
    ///
    /// El patron real: una display list hace `gsDPSetTextureImage` y **salta** a otra que trae el
    /// `gsDPSetTileSize` y los triangulos. Buscando el tamano en las lineas de al lado se quedan
    /// 72 de las 883 texturas del juego sin resolver —las ocho de la salpicadura de agua entre
    /// ellas—, porque su tamano esta al otro lado del salto.
    #[test]
    fn la_textura_atraviesa_el_salto() {
        let src = r"
static const Vtx cuadro_vtx[] = {
    {{{  -64,    0,    0}, 0, {    0, 2016}, {0xff, 0xff, 0xff, 0xff}}},
    {{{   64,    0,    0}, 0, {  992, 2016}, {0xff, 0xff, 0xff, 0xff}}},
    {{{   64,  256,    0}, 0, {  992,    0}, {0xff, 0xff, 0xff, 0xff}}},
};

const Gfx dibuja_dl[] = {
    gsSPClearGeometryMode(G_LIGHTING),
    gsDPSetTileSize(0, 0, 0, (32 - 1) << G_TEXTURE_IMAGE_FRAC, (64 - 1) << G_TEXTURE_IMAGE_FRAC),
    gsSPVertex(cuadro_vtx, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};

const Gfx raiz_dl[] = {
    gsDPSetTextureImage(G_IM_FMT_RGBA, G_IM_SIZ_16b, 1, mi_textura_0402A5C8),
    gsSPBranchList(dibuja_dl),
};
";
        let mallas = MeshCompiler::parse_content(src);
        let raiz = mallas
            .iter()
            .find(|m| m.name == "raiz_dl")
            .expect("la raiz produce malla");

        let t = raiz
            .textura
            .as_ref()
            .expect("la textura tiene que cruzar el salto");
        assert_eq!(t.simbolo, "mi_textura_0402A5C8");
        assert_eq!(t.formato, "RGBA");
        assert_eq!(t.bits, "16b");
        assert_eq!((t.ancho, t.alto), (32, 64), "el tamano esta tras el salto");
    }

    /// **Una malla sin comandos de textura no se inventa ninguna.**
    ///
    /// Marcar de mas seria peor que marcar de menos: el renderizador pintaria el malva de «falta
    /// la imagen» sobre geometria que en el juego es de color plano y esta bien asi.
    #[test]
    fn sin_textura_no_hay_textura() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, { 0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 1, 0, 0}, 0, { 0, 0}, {0x11, 0x22, 0x33, 0xff}}},
    {{{ 0, 1, 0}, 0, { 0, 0}, {0x11, 0x22, 0x33, 0xff}}},
};

const Gfx llano_dl[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};
";
        let mallas = MeshCompiler::parse_content(src);
        assert!(mallas[0].textura.is_none());
    }
    /// **Los nueve numeros de una luz se leen en su sitio, y la direccion con signo.**
    ///
    /// Leyendo la direccion sin signo, un `0xd8` —que es -40— saldria como 216 y todas las luces
    /// del juego apuntarian al mismo octante.
    #[test]
    fn la_luz_se_lee_con_su_direccion_firmada() {
        let src = r"
static const Lights1 goomba_seg8_lights_080194D0 = gdSPDefLights1(
    0x15, 0x0b, 0x04,
    0x54, 0x2e, 0x10, 0x28, 0xd8, 0x28
);
";
        let luces = MeshCompiler::luces_de(src);
        assert_eq!(luces.len(), 1);

        let (nombre, d) = &luces[0];
        assert_eq!(nombre, "goomba_seg8_lights_080194D0");
        assert_eq!(d.ambiente, [0x15, 0x0B, 0x04]);
        assert_eq!(d.difusa, [0x54, 0x2E, 0x10]);
        assert_eq!(d.direccion, [40, -40, 40], "0xd8 es menos cuarenta");
    }

    /// **La luz atraviesa el salto, como la textura.**
    ///
    /// Y las dos mitades —`.l` y `.a`— apuntan al mismo simbolo, asi que se guarda uno.
    #[test]
    fn la_luz_atraviesa_el_salto() {
        let src = r"
static const Vtx v[] = {
    {{{ 0, 0, 0}, 0, { 0, 0}, {0x00, 0x7f, 0x00, 0xff}}},
    {{{ 1, 0, 0}, 0, { 0, 0}, {0x00, 0x7f, 0x00, 0xff}}},
    {{{ 0, 1, 0}, 0, { 0, 0}, {0x00, 0x7f, 0x00, 0xff}}},
};

const Gfx dibuja_dl[] = {
    gsSPVertex(v, 3, 0),
    gsSP1Triangle( 0,  1,  2, 0x0),
    gsSPEndDisplayList(),
};

const Gfx raiz_dl[] = {
    gsSPLight(&mi_luz_0801AD30.l, 1),
    gsSPLight(&mi_luz_0801AD30.a, 2),
    gsSPBranchList(dibuja_dl),
};
";
        let mallas = MeshCompiler::parse_content(src);
        let raiz = mallas
            .iter()
            .find(|m| m.name == "raiz_dl")
            .expect("la raiz produce malla");

        assert_eq!(
            raiz.luz.as_ref().map(|l| l.simbolo.as_str()),
            Some("mi_luz_0801AD30"),
            "sin el sufijo .l ni .a"
        );
    }
}
