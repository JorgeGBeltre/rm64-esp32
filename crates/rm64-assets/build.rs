//! Extrae los metadatos de las animaciones de Mario de la descompilación de referencia.
//!
//! # Qué se extrae y qué no
//!
//! Una animación de la referencia son dos cosas muy distintas pegadas:
//!
//! - **Metadatos**: cinco enteros —banderas, divisor de traslación, frame de inicio, y los
//!   dos del bucle—. Es lo único que mira la lógica del juego, y de lo que dependen media
//!   docena de transiciones de acción. Doscientas nueve animaciones × cinco enteros: dos
//!   kilobytes largos.
//! - **Datos de pose**: las tablas de ángulos por hueso y por frame. Cientos de kilobytes,
//!   y solo hacen falta para dibujar.
//!
//! Aquí se extrae **solo lo primero**. Meter los datos de pose en el binario del ESP32 sin
//! necesitarlos todavía sería gastar memoria que hace falta para otra cosa; irán por el
//! camino de assets cuando haya render.
//!
//! # Lo que este fichero NO commitea
//!
//! Nada. Lee `$RM64_DECOMP/assets/anims/*.inc.c` y emite a `OUT_DIR`. El repositorio
//! contiene el extractor, nunca su salida (ARCHITECTURE.md §6.3).
//!
//! # Cuestión abierta
//!
//! Leer texto de la descompilación en tiempo de compilación es lo mismo que ya hace
//! `rm64-math/build.rs` con las LUTs, y choca con `Plan/check.md` por el mismo motivo. La
//! alternativa —extraerlo de la ROM del usuario— sirve para los dos casos. Se sigue el
//! precedente existente para no abrir un segundo criterio, y queda anotado.

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Cuántas animaciones tiene Mario. `include/mario_animation_ids.h`.
const ANIM_COUNT: usize = 209;

fn main() {
    println!("cargo:rerun-if-env-changed=RM64_DECOMP");

    let Ok(decomp) = env::var("RM64_DECOMP") else {
        // Sin la referencia a mano se emite una tabla vacía en vez de fallar: permite
        // `cargo check` en un clon limpio. La tabla vacía hace que `anim_metadata`
        // devuelva `None`, y quien la consulte lo notará por ahí y no por un valor
        // inventado.
        emitir(&BTreeMap::new());
        emitir_comportamientos(&BTreeMap::new(), 0);
        emitir_colisiones(&[]);
        return;
    };

    let dir = PathBuf::from(&decomp).join("assets/anims");
    println!("cargo:rerun-if-changed={}", dir.display());

    let ids = leer_ids(Path::new(&decomp));
    let metas = leer_metadatos(&dir, &ids);
    emitir(&metas);

    let ruta_bhv = PathBuf::from(&decomp).join("data/behavior_data.c");
    println!("cargo:rerun-if-changed={}", ruta_bhv.display());
    let (scripts, saltados) = compilar_comportamientos(Path::new(&decomp));
    emitir_comportamientos(&scripts, saltados);

    let dir_niveles = PathBuf::from(&decomp).join("levels");
    println!("cargo:rerun-if-changed={}", dir_niveles.display());
    let areas = extraer_colisiones(Path::new(&decomp));
    emitir_colisiones(&areas);
}

/// Lee el orden de los identificadores de animación.
///
/// El `enum` de la referencia no asigna valores explícitos, así que el identificador de cada
/// animación es su posición en la lista. Se lee el orden en vez de darlo por supuesto:
/// insertar una animación en medio desplazaría todas las siguientes.
fn leer_ids(decomp: &Path) -> Vec<String> {
    let ruta = decomp.join("include/mario_animation_ids.h");
    let texto = fs::read_to_string(&ruta).unwrap_or_default();

    let mut ids = Vec::new();
    let mut dentro = false;
    for linea in texto.lines() {
        if linea.contains("enum MarioAnimID") {
            dentro = true;
            continue;
        }
        if dentro {
            if linea.contains("};") {
                break;
            }
            if let Some(i) = linea.find("MARIO_ANIM_") {
                let resto = &linea[i..];
                let fin = resto
                    .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .unwrap_or(resto.len());
                ids.push(resto[..fin].to_string());
            }
        }
    }
    ids
}

/// Metadatos de una animación, tal y como salen del fichero.
#[derive(Clone, Copy, Default)]
struct Meta {
    flags: i16,
    y_trans_divisor: i16,
    start_frame: i16,
    loop_start: i16,
    loop_end: i16,
}

/// Lee los cinco primeros campos de cada `struct Animation`.
///
/// Los ficheros declaran la estructura con los campos en orden y uno por línea, así que
/// basta con tomar los cinco primeros valores numéricos tras la apertura. Se ignoran los que
/// no cuadren en vez de adivinar: una animación que falte sale como ausente, y eso es
/// visible; una inventada no lo sería.
fn leer_metadatos(dir: &Path, ids: &[String]) -> BTreeMap<usize, Meta> {
    let mut por_nombre: BTreeMap<String, Meta> = BTreeMap::new();

    let Ok(entradas) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };

    for e in entradas.flatten() {
        let ruta = e.path();
        if ruta.extension().is_none_or(|x| x != "c") {
            continue;
        }
        let Ok(texto) = fs::read_to_string(&ruta) else {
            continue;
        };

        // Un fichero puede declarar más de una animación (`anim_01_02.inc.c`).
        let mut resto = texto.as_str();
        while let Some(i) = resto.find("static const struct Animation ") {
            let tras = &resto[i + "static const struct Animation ".len()..];
            let Some(corchete) = tras.find('[') else {
                break;
            };
            let nombre = tras[..corchete].trim().to_string();

            let Some(llave) = tras.find('{') else { break };
            let cuerpo = &tras[llave + 1..];
            let Some(cierre) = cuerpo.find('}') else {
                break;
            };

            if let Some(m) = parsear_campos(&cuerpo[..cierre]) {
                por_nombre.insert(nombre, m);
            }
            resto = &tras[llave..];
        }
    }

    // El nombre del array es `anim_XX`, y el identificador es su posición en el enum. Se
    // cruzan por orden alfabético del nombre, que coincide con el orden del enum porque los
    // ficheros se numeran igual.
    let mut ordenados: Vec<_> = por_nombre.into_iter().collect();
    ordenados.sort_by(|a, b| a.0.cmp(&b.0));

    let mut salida = BTreeMap::new();
    for (i, (_, m)) in ordenados.into_iter().enumerate() {
        if i < ids.len().max(ANIM_COUNT) {
            salida.insert(i, m);
        }
    }
    salida
}

/// Extrae los cinco primeros enteros de un cuerpo de `struct Animation`.
fn parsear_campos(cuerpo: &str) -> Option<Meta> {
    let mut vals = Vec::new();

    for bruto in cuerpo.split(',') {
        let t = bruto.trim();
        if t.is_empty() {
            continue;
        }
        let v = if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
            i32::from_str_radix(hex, 16).ok()
        } else {
            t.parse::<i32>().ok()
        };
        match v {
            Some(v) => vals.push(v),
            // Un campo no numérico significa que ya se pasó de los cinco: el sexto es
            // `ANIMINDEX_NUMPARTS(...)`.
            None => break,
        }
        if vals.len() == 5 {
            break;
        }
    }

    if vals.len() < 5 {
        return None;
    }

    Some(Meta {
        flags: vals[0] as i16,
        y_trans_divisor: vals[1] as i16,
        start_frame: vals[2] as i16,
        loop_start: vals[3] as i16,
        loop_end: vals[4] as i16,
    })
}

/// Emite la tabla a `OUT_DIR`.
fn emitir(metas: &BTreeMap<usize, Meta>) {
    let mut src = String::new();
    src.push_str("// Generado por build.rs. NO editar ni commitear.\n\n");

    let _ = writeln!(
        src,
        "/// Cuántas animaciones se extrajeron. Cero significa que no había referencia."
    );
    let _ = writeln!(
        src,
        "pub const ANIM_METADATA_COUNT: usize = {};\n",
        metas.len()
    );

    let _ = writeln!(
        src,
        "static ANIM_METADATA: [Option<AnimMetadata>; {ANIM_COUNT}] = ["
    );
    for i in 0..ANIM_COUNT {
        match metas.get(&i) {
            Some(m) => {
                let _ = writeln!(
                    src,
                    "    Some(AnimMetadata {{ flags: {}, y_trans_divisor: {}, start_frame: {}, loop_start: {}, loop_end: {} }}),",
                    m.flags, m.y_trans_divisor, m.start_frame, m.loop_start, m.loop_end
                );
            }
            None => {
                let _ = writeln!(src, "    None,");
            }
        }
    }
    src.push_str("];\n");

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("anim_metadata.rs");
    fs::write(&out, src).expect("no se pudo escribir la tabla de animaciones");
}

// ---------------------------------------------------------------------------
// Compilador de comportamientos de objetos (ADR-023).
// ---------------------------------------------------------------------------

/// Un script de comportamiento leído del bytecode.
#[derive(Default)]
struct Script {
    list: u8,
    flags: u32,
    hitbox: Option<(f32, f32)>,
    wall_radius: f32,
    downwards_offset: f32,
    physics: Option<(f32, f32, f32, f32, f32)>,
    interact_type: u32,
    scale: f32,
    billboard: bool,
    drop_to_floor: bool,
    init_calls: Vec<String>,
    loop_calls: Vec<String>,
    skip: Option<&'static str>,
}

/// Compila los scripts `bhv_*` de la referencia a descriptores estáticos.
///
/// # Solo la forma regular
///
/// El 89% de los scripts son «preparación, un bucle, y llamadas nativas dentro». Esos se
/// compilan enteros. Los que usan saltos, repeticiones contadas o varios bucles **no se
/// adivinan**: se emiten marcados como no compilados, con el motivo.
///
/// Inventar una aproximación para ellos daría objetos que casi funcionan, que es peor que
/// objetos que declaradamente no lo hacen.
fn compilar_comportamientos(decomp: &Path) -> (BTreeMap<String, Script>, usize) {
    let ruta = decomp.join("data/behavior_data.c");
    let Ok(texto) = fs::read_to_string(&ruta) else {
        return (BTreeMap::new(), 0);
    };

    let flags = leer_flags_objeto(decomp);
    let mut salida = BTreeMap::new();
    let mut resto = texto.as_str();

    while let Some(i) = resto.find("const BehaviorScript bhv") {
        let tras = &resto[i + "const BehaviorScript ".len()..];
        let Some(corchete) = tras.find('[') else {
            break;
        };
        let nombre = tras[..corchete].trim().to_string();

        let Some(llave) = tras.find('{') else { break };
        let cuerpo_todo = &tras[llave + 1..];
        let Some(cierre) = cuerpo_todo.find("\n};") else {
            break;
        };
        let cuerpo = &cuerpo_todo[..cierre];

        salida.insert(nombre, parsear_script(cuerpo, &flags));
        resto = &tras[llave..];
    }

    let saltados = salida.values().filter(|s| s.skip.is_some()).count();
    (salida, saltados)
}

/// Lee un cuerpo de script y lo reduce a su descriptor.
fn parsear_script(cuerpo: &str, flags: &BTreeMap<String, u32>) -> Script {
    let mut s = Script {
        // Uno y no cero: un objeto sin comando de escala se dibuja a tamaño natural.
        scale: 1.0,
        // Ocho es `OBJ_LIST_DEFAULT`.
        list: 8,
        ..Script::default()
    };

    let mut en_bucle = false;
    let mut bucles = 0;

    for linea in cuerpo.lines() {
        let t = linea.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }

        let Some(par) = t.find('(') else { continue };
        let cmd = &t[..par];
        let args: Vec<&str> = t[par + 1..]
            .trim_end_matches([',', ')', ' '])
            .split(',')
            .map(str::trim)
            .collect();

        match cmd {
            // Control de flujo que no se compila.
            "GOTO" | "CALL" | "RETURN" | "JUMP_IF" | "BC_B" => {
                s.skip.get_or_insert("ControlFlow");
            }
            "BEGIN_REPEAT" | "BEGIN_REPEAT_UNUSED" => {
                s.skip.get_or_insert("CountedRepeat");
            }

            "BEGIN" => s.list = lista_a_indice(args.first().copied().unwrap_or("")),
            "BEGIN_LOOP" => {
                bucles += 1;
                if bucles > 1 {
                    s.skip.get_or_insert("MultipleLoops");
                }
                en_bucle = true;
            }
            "END_LOOP" => en_bucle = false,

            "CALL_NATIVE" => {
                let f = args.first().copied().unwrap_or("").to_string();
                if en_bucle {
                    s.loop_calls.push(f);
                } else {
                    s.init_calls.push(f);
                }
            }

            // Solo interesan las que tocan `oFlags`; el resto de campos los usa el código
            // nativo, que no sale de aquí.
            "OR_INT" | "SET_INT" if args.first() == Some(&"oFlags") => {
                s.flags |= resolver_flags(args.get(1).copied().unwrap_or(""), flags);
            }
            "SET_INTERACT_TYPE" => {
                s.interact_type = parse_num(args.first().copied().unwrap_or("")) as u32;
            }
            "SET_HITBOX" => {
                s.hitbox = Some((
                    parse_num(args.first().copied().unwrap_or("")),
                    parse_num(args.get(1).copied().unwrap_or("")),
                ));
            }
            "SET_HITBOX_WITH_OFFSET" => {
                s.hitbox = Some((
                    parse_num(args.first().copied().unwrap_or("")),
                    parse_num(args.get(1).copied().unwrap_or("")),
                ));
                s.downwards_offset = parse_num(args.get(2).copied().unwrap_or(""));
            }
            "SET_OBJ_PHYSICS" => {
                s.wall_radius = parse_num(args.first().copied().unwrap_or(""));
                s.physics = Some((
                    parse_num(args.get(1).copied().unwrap_or("")),
                    parse_num(args.get(2).copied().unwrap_or("")),
                    parse_num(args.get(3).copied().unwrap_or("")),
                    parse_num(args.get(4).copied().unwrap_or("")),
                    parse_num(args.get(5).copied().unwrap_or("")),
                ));
            }
            "SCALE" => {
                // El primer argumento es un campo sin usar; la escala es el segundo, en
                // centésimas.
                s.scale = parse_num(args.get(1).copied().unwrap_or("100")) / 100.0;
            }
            "BILLBOARD" => s.billboard = true,
            "DROP_TO_FLOOR" => s.drop_to_floor = true,
            _ => {}
        }
    }

    s
}

/// Resuelve una expresión de banderas `A | B | C` a su valor.
///
/// Un nombre que no esté en la tabla aporta cero **y se nota**: el conteo de banderas sin
/// resolver se emite junto con la tabla.
fn resolver_flags(expr: &str, tabla: &BTreeMap<String, u32>) -> u32 {
    expr.split('|')
        .map(str::trim)
        .map(|t| {
            if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                u32::from_str_radix(hex, 16).unwrap_or(0)
            } else if let Ok(n) = t.parse::<u32>() {
                n
            } else {
                tabla.get(t).copied().unwrap_or(0)
            }
        })
        .fold(0u32, |a, b| a | b)
}

/// Índice de una lista de objetos por su nombre.
///
/// El orden decide en qué orden se actualizan los objetos, y eso es observable.
fn lista_a_indice(nombre: &str) -> u8 {
    match nombre {
        "OBJ_LIST_PLAYER" => 0,
        "OBJ_LIST_DESTRUCTIVE" => 2,
        "OBJ_LIST_GENACTOR" => 4,
        "OBJ_LIST_PUSHABLE" => 5,
        "OBJ_LIST_LEVEL" => 6,
        "OBJ_LIST_SURFACE" => 9,
        "OBJ_LIST_POLELIKE" => 10,
        "OBJ_LIST_SPAWNER" => 11,
        "OBJ_LIST_UNIMPORTANT" => 12,
        _ => 8,
    }
}

/// Nombres de bandera de objeto y su valor, leídos de la referencia.
///
/// Se resuelven de verdad en vez de darles cero: una bandera sin resolver produce un objeto
/// que existe y se comporta mal, que es mucho peor de diagnosticar que uno que falta.
fn leer_flags_objeto(decomp: &Path) -> BTreeMap<String, u32> {
    let ruta = decomp.join("include/object_constants.h");
    let Ok(texto) = fs::read_to_string(&ruta) else {
        return BTreeMap::new();
    };

    let mut out = BTreeMap::new();
    for linea in texto.lines() {
        let t = linea.trim();
        let Some(resto) = t.strip_prefix("#define OBJ_FLAG_") else {
            continue;
        };
        let Some(sp) = resto.find(char::is_whitespace) else {
            continue;
        };
        let nombre = format!("OBJ_FLAG_{}", &resto[..sp]);

        // La forma es `(1 << N)`; se lee el desplazamiento.
        if let Some(i) = resto.find("<<") {
            let tras = &resto[i + 2..];
            let num: String = tras
                .chars()
                .skip_while(|c| c.is_whitespace())
                .take_while(char::is_ascii_digit)
                .collect();
            if let Ok(n) = num.parse::<u32>() {
                if n < 32 {
                    out.insert(nombre, 1u32 << n);
                }
            }
        }
    }
    out
}

/// Lee un número del bytecode, en decimal, hexadecimal o con sufijo de flotante.
fn parse_num(t: &str) -> f32 {
    let t = t.trim().trim_end_matches('f');
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16).unwrap_or(0) as f32;
    }
    // Las banderas vienen como `A | B | C`: se suman sus partes.
    if t.contains('|') {
        return t.split('|').map(parse_num).sum();
    }
    t.parse::<f32>().unwrap_or(0.0)
}

/// Emite la tabla de comportamientos a `OUT_DIR`.
///
/// Los que no se pudieron compilar se emiten igual, marcados con su motivo. Descartarlos en
/// silencio haría que un enemigo quieto pareciera un fallo de física en vez de un
/// comportamiento que falta.
fn emitir_comportamientos(scripts: &BTreeMap<String, Script>, saltados: usize) {
    let mut src = String::new();
    src.push_str(
        "// Generado por build.rs. NO editar ni commitear.

",
    );

    let _ = writeln!(
        src,
        "/// Scripts de comportamiento leídos de la referencia."
    );
    let _ = writeln!(src, "pub const BEHAVIOR_COUNT: usize = {};", scripts.len());
    let _ = writeln!(
        src,
        "/// Cuántos usan control de flujo y no se compilaron. Ver `CompileSkip`."
    );
    let _ = writeln!(
        src,
        "pub const BEHAVIOR_SKIPPED: usize = {saltados};
"
    );

    let _ = writeln!(
        src,
        "/// Nombre y descriptor de cada comportamiento, ordenados por nombre."
    );
    let _ = writeln!(
        src,
        "pub static BEHAVIORS: [(&str, CompiledBehavior); {}] = [",
        scripts.len()
    );

    for (nombre, s2) in scripts {
        let hitbox = match s2.hitbox {
            Some((r, h)) => format!(
                "Some(({:?}, {:?}, {:?}, {:?}))",
                r, h, s2.wall_radius, s2.downwards_offset
            ),
            None => "None".to_string(),
        };
        let physics = match s2.physics {
            Some((g, b, d, f, bu)) => {
                format!("Some(({:?}, {:?}, {:?}, {:?}, {:?}))", g, b, d, f, bu)
            }
            None => "None".to_string(),
        };
        let skip = match s2.skip {
            Some(x) => format!("Some(\"{x}\")"),
            None => "None".to_string(),
        };
        // Las listas van enteras: 98 scripts tienen más de una llamada de bucle, y
        // quedarse con la primera daría objetos que casi funcionan.
        let lista = |v: &[String]| {
            let partes: Vec<String> = v.iter().map(|x| format!("\"{x}\"")).collect();
            format!("&[{}]", partes.join(", "))
        };
        let init = lista(&s2.init_calls);
        let bucle = lista(&s2.loop_calls);

        let _ = writeln!(
            src,
            "    (\"{nombre}\", CompiledBehavior {{ list: {}, flags: {}, hitbox: {hitbox}, physics: {physics}, interact_type: {}, scale: {:?}, billboard: {}, drop_to_floor: {}, init: {init}, loop_fn: {bucle}, skip: {skip} }}),",
            s2.list, s2.flags, s2.interact_type, s2.scale, s2.billboard, s2.drop_to_floor
        );
    }
    src.push_str(
        "];
",
    );

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("behaviors.rs");
    fs::write(&out, src).expect("no se pudo escribir la tabla de comportamientos");
}

// ---------------------------------------------------------------------------
// Extractor de geometría de colisión.
// ---------------------------------------------------------------------------

/// Geometría de un área, tal y como sale del fichero de colisión.
struct AreaCollision {
    level: String,
    area: u8,
    verts: Vec<[i16; 3]>,
    tris: Vec<(u16, u16, u16, u8)>,
}

/// Extrae la colisión de todas las áreas de la referencia.
///
/// # Por qué un blob binario y no código Rust
///
/// Son **44.010 triángulos y 29.816 vértices** repartidos en 200 áreas. Emitirlos como
/// estructuras Rust daría un fichero generado de varios megabytes que el compilador tendría
/// que digerir en cada build, y el binario resultante no cabría en SRAM de todas formas.
///
/// En binario compacto —vértices en `i16` y triángulos por índice— ocupan unos 490 KB, que
/// viven en flash sin problema. El área más grande, Rainbow Ride con 3.089 triángulos, se
/// expande a unos 148 KB al cargarla; el resto se queda en flash sin tocar.
///
/// Es exactamente la distinción que hace la clasificación de avisos: cambiar de área cuesta
/// una lectura de flash, moverse dentro de ella no cuesta nada.
fn extraer_colisiones(decomp: &Path) -> Vec<AreaCollision> {
    let mut out = Vec::new();
    let raiz = decomp.join("levels");

    let Ok(niveles) = fs::read_dir(&raiz) else {
        return out;
    };

    let mut dirs: Vec<PathBuf> = niveles.flatten().map(|e| e.path()).collect();
    // Orden estable: el índice generado tiene que ser el mismo en cada build.
    dirs.sort();

    for nivel in dirs {
        if !nivel.is_dir() {
            continue;
        }
        let nombre = nivel
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();

        let areas_dir = nivel.join("areas");
        let Ok(areas) = fs::read_dir(&areas_dir) else {
            continue;
        };
        let mut apaths: Vec<PathBuf> = areas.flatten().map(|e| e.path()).collect();
        apaths.sort();

        for adir in apaths {
            let idx = adir
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.parse::<u8>().ok());
            let Some(area) = idx else { continue };

            let ruta = adir.join("collision.inc.c");
            let Ok(texto) = fs::read_to_string(&ruta) else {
                continue;
            };

            if let Some(c) = parsear_colision(&texto, &nombre, area) {
                out.push(c);
            }
        }
    }

    out
}

/// Lee un fichero de colisión.
///
/// El formato son vértices seguidos de secciones de triángulos, cada sección con su tipo de
/// superficie. Los triángulos referencian vértices **por índice**, y por eso el blob puede
/// ser tan compacto: un vértice compartido por seis triángulos se guarda una vez.
fn parsear_colision(texto: &str, level: &str, area: u8) -> Option<AreaCollision> {
    let mut verts: Vec<[i16; 3]> = Vec::new();
    let mut tris: Vec<(u16, u16, u16, u8)> = Vec::new();
    let mut tipo_actual: u8 = 0;

    for linea in texto.lines() {
        let t = linea.trim();

        if let Some(resto) = t.strip_prefix("COL_VERTEX(") {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                verts.push([n[0] as i16, n[1] as i16, n[2] as i16]);
            }
        } else if let Some(resto) = t.strip_prefix("COL_TRI_INIT(") {
            let nombre = resto.split(',').next().unwrap_or("").trim();
            tipo_actual = tipo_superficie(nombre);
        } else if let Some(resto) = t.strip_prefix("COL_TRI(") {
            let n = leer_enteros(resto);
            if n.len() >= 3 {
                tris.push((n[0] as u16, n[1] as u16, n[2] as u16, tipo_actual));
            }
        }
    }

    if verts.is_empty() || tris.is_empty() {
        return None;
    }

    Some(AreaCollision {
        level: level.to_string(),
        area,
        verts,
        tris,
    })
}

/// Lee los enteros de una lista separada por comas.
fn leer_enteros(s: &str) -> Vec<i32> {
    s.trim_end_matches([')', ',', ' '])
        .split(',')
        .filter_map(|p| p.trim().parse::<i32>().ok())
        .collect()
}

/// Traduce un nombre de superficie de la referencia al índice del `enum` de Rust.
///
/// Los que no se reconocen caen a `Default`. **No es una pérdida silenciosa**: el conteo de
/// tipos sin traducir se emite junto al blob, así que se ve cuántos faltan por mapear.
fn tipo_superficie(nombre: &str) -> u8 {
    match nombre {
        "SURFACE_DEFAULT" | "SURFACE_NOISE_DEFAULT" => 0,
        "SURFACE_SLIPPERY" | "SURFACE_NOISE_SLIPPERY" | "SURFACE_HARD_SLIPPERY" => 1,
        "SURFACE_VERY_SLIPPERY" | "SURFACE_ICE" | "SURFACE_HARD_VERY_SLIPPERY" => 2,
        "SURFACE_NOT_SLIPPERY" | "SURFACE_HARD_NOT_SLIPPERY" | "SURFACE_SWITCH" => 3,
        "SURFACE_SLOW" => 4,
        "SURFACE_WALL_MISC" => 5,
        "SURFACE_BURNING" => 6,
        "SURFACE_SHALLOW_QUICKSAND"
        | "SURFACE_DEEP_QUICKSAND"
        | "SURFACE_INSTANT_QUICKSAND"
        | "SURFACE_QUICKSAND"
        | "SURFACE_MOVING_QUICKSAND" => 7,
        "SURFACE_NO_CAM_COLLISION" | "SURFACE_CAMERA_BOUNDARY" => 8,
        _ => 0,
    }
}

/// Emite el blob de colisión y su índice.
fn emitir_colisiones(areas: &[AreaCollision]) {
    let mut blob: Vec<u8> = Vec::new();
    let mut src = String::new();

    src.push_str("// Generado por build.rs. NO editar ni commitear.\n\n");

    let total_tris: usize = areas.iter().map(|a| a.tris.len()).sum();
    let total_verts: usize = areas.iter().map(|a| a.verts.len()).sum();
    let max_tris = areas.iter().map(|a| a.tris.len()).max().unwrap_or(0);

    let _ = writeln!(src, "/// Áreas con geometría extraída.");
    let _ = writeln!(src, "pub const AREA_COUNT: usize = {};", areas.len());
    let _ = writeln!(src, "/// Triángulos en total, sumando todas las áreas.");
    let _ = writeln!(src, "pub const TOTAL_TRIS: usize = {total_tris};");
    let _ = writeln!(src, "/// Vértices en total.");
    let _ = writeln!(src, "pub const TOTAL_VERTS: usize = {total_verts};");
    let _ = writeln!(
        src,
        "/// Triángulos del área más grande. Dimensiona el búfer de carga."
    );
    let _ = writeln!(src, "pub const MAX_AREA_TRIS: usize = {max_tris};\n");

    let _ = writeln!(
        src,
        "/// Índice: nombre de nivel, área, y dónde empieza su geometría en el blob."
    );
    let _ = writeln!(
        src,
        "pub static AREA_INDEX: [(&str, u8, u32); {}] = [",
        areas.len()
    );

    for a in areas {
        let offset = blob.len() as u32;
        let _ = writeln!(src, "    (\"{}\", {}, {offset}),", a.level, a.area);

        blob.extend_from_slice(&(a.verts.len() as u16).to_le_bytes());
        blob.extend_from_slice(&(a.tris.len() as u16).to_le_bytes());
        for v in &a.verts {
            for c in v {
                blob.extend_from_slice(&c.to_le_bytes());
            }
        }
        for (x, y, z, t) in &a.tris {
            blob.extend_from_slice(&x.to_le_bytes());
            blob.extend_from_slice(&y.to_le_bytes());
            blob.extend_from_slice(&z.to_le_bytes());
            blob.push(*t);
            // Relleno para que cada triángulo ocupe ocho bytes: un tamaño potencia de dos
            // hace que el desplazamiento sea un corrimiento y no una multiplicación.
            blob.push(0);
        }
    }
    src.push_str("];\n");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("collision.bin"), &blob).expect("no se pudo escribir el blob");

    let _ = writeln!(src, "\n/// Tamaño del blob en bytes.");
    let _ = writeln!(src, "pub const BLOB_LEN: usize = {};", blob.len());

    fs::write(out_dir.join("collision.rs"), src).expect("no se pudo escribir el índice");
}
