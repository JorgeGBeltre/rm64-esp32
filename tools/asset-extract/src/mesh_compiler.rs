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

use std::collections::HashMap;

use rm64_assets::Vertex;

/// Una malla ya resuelta: vértices propios e índices que los referencian.
#[derive(Clone, Debug, Default)]
pub struct CompiledMesh {
    /// El nombre de la display list de la que salió, para poder rastrearla.
    pub name: String,
    /// Vértices sin repetir.
    pub vertices: Vec<Vertex>,
    /// Índices, de tres en tres.
    pub indices: Vec<u16>,
    /// Si los cuatro bytes de color de sus vértices son en realidad una normal.
    ///
    /// Sale del bit `G_LIGHTING` del modo de geometría vigente cuando se emitieron los
    /// triángulos, no de los vértices. Ver `rm64_assets::mesh_flags::NORMALS`.
    pub normals: bool,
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

/// Compilador de display lists a mallas.
pub struct MeshCompiler;

impl MeshCompiler {
    /// Compila todas las display lists de un fichero de modelo.
    ///
    /// Devuelve una malla por cada `Gfx[]` que emita al menos un triángulo. Las display lists
    /// que solo cambian estado —hay muchas— no producen malla y no son un error.
    #[must_use]
    pub fn parse_content(src: &str) -> Vec<CompiledMesh> {
        let arrays = Self::parse_vertex_arrays(src);
        Self::parse_display_lists(src, &arrays)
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
                        _pad: [0, 0],
                    });
                }
            }

            if !verts.is_empty() {
                fuera.insert(nombre, verts);
            }
        }

        fuera
    }

    /// Recorre cada `Gfx[]` simulando la caché de vértices.
    fn parse_display_lists(src: &str, arrays: &HashMap<String, Vec<Vertex>>) -> Vec<CompiledMesh> {
        let mut fuera = Vec::new();

        for (inicio, _) in src.match_indices("Gfx ") {
            let resto = &src[inicio..];
            let Some(nombre) = Self::nombre_de_array(resto, "Gfx ") else {
                continue;
            };
            let Some(cuerpo) = Self::cuerpo_del_array(resto) else {
                continue;
            };

            if let Some(m) = Self::compila_display_list(&nombre, cuerpo, arrays) {
                fuera.push(m);
            }
        }

        fuera
    }

    /// El intérprete propiamente dicho.
    fn compila_display_list(
        nombre: &str,
        cuerpo: &str,
        arrays: &HashMap<String, Vec<Vertex>>,
    ) -> Option<CompiledMesh> {
        let mut cache: [Option<Vertex>; CACHE] = [None; CACHE];
        let mut malla = CompiledMesh {
            name: nombre.to_string(),
            ..CompiledMesh::default()
        };
        // Mapa de vértice a índice, para no repetir: una malla típica reutiliza cada vértice
        // en varios triángulos, y sin esto el blob crecería por tres.
        let mut vistos: HashMap<[u8; 16], u16> = HashMap::new();

        // El bit de iluminación vigente. Empieza apagado: una display list que no lo toque
        // dibuja con color de vértice, que es el caso mayoritario en la geometría de nivel.
        let mut iluminando = false;

        for linea in cuerpo.lines() {
            let l = linea.trim();

            // El modo de geometría decide qué SIGNIFICAN los cuatro bytes de color, así que hay
            // que seguirlo aunque no cambie ni un vértice.
            if l.starts_with("gsSPSetGeometryMode") && l.contains("G_LIGHTING") {
                iluminando = true;
            } else if l.starts_with("gsSPClearGeometryMode") && l.contains("G_LIGHTING") {
                iluminando = false;
            } else if let Some(args) = Self::llamada(l, "gsSPGeometryMode") {
                // La forma de dos argumentos: primero lo que apaga, después lo que enciende.
                if let Some((apaga, enciende)) = args.split_once(',') {
                    if apaga.contains("G_LIGHTING") {
                        iluminando = false;
                    }
                    if enciende.contains("G_LIGHTING") {
                        iluminando = true;
                    }
                }
            }

            if let Some(args) = Self::llamada(l, "gsSPVertex") {
                Self::carga_vertices(&args, arrays, &mut cache);
            } else if let Some(args) = Self::llamada(l, "gsSP2Triangles") {
                let n = Self::enteros(&args);
                if n.len() >= 8 {
                    Self::emite(&cache, &mut malla, &mut vistos, n[0], n[1], n[2]);
                    Self::emite(&cache, &mut malla, &mut vistos, n[4], n[5], n[6]);
                }
            } else if let Some(args) = Self::llamada(l, "gsSP1Triangle") {
                let n = Self::enteros(&args);
                if n.len() >= 3 {
                    Self::emite(&cache, &mut malla, &mut vistos, n[0], n[1], n[2]);
                }
            }
            // Todo lo demás cambia estado de render, no geometría. Se ignora a propósito.

            // Se anota en cuanto se emite algo: si la lista mezclara tramos iluminados y sin
            // iluminar —no se ha visto, pero nada lo impide— la malla queda marcada como
            // iluminada, que es el lado seguro: se pinta neutra en vez de con basura.
            if !malla.indices.is_empty() && iluminando {
                malla.normals = true;
            }
        }

        if malla.indices.is_empty() {
            None
        } else {
            Some(malla)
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

    /// Mete un triángulo en la malla, reutilizando vértices ya emitidos.
    fn emite(
        cache: &[Option<Vertex>; CACHE],
        malla: &mut CompiledMesh,
        vistos: &mut HashMap<[u8; 16], u16>,
        a: i64,
        b: i64,
        c: i64,
    ) {
        let mut idx = [0_u16; 3];

        for (k, &i) in [a, b, c].iter().enumerate() {
            let Ok(i) = usize::try_from(i) else {
                return;
            };
            // Un índice fuera de la caché, o un hueco sin cargar, significa que la display list
            // no se entendió. Se descarta el triángulo entero: media cara es peor que ninguna.
            let Some(Some(v)) = cache.get(i) else {
                return;
            };

            let clave = Self::clave(v);
            let n = vistos.len();
            let entrada = *vistos.entry(clave).or_insert_with(|| {
                malla.vertices.push(*v);
                u16::try_from(n).unwrap_or(u16::MAX)
            });
            idx[k] = entrada;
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

    /// Si la línea es una llamada a `macro`, devuelve sus argumentos.
    fn llamada(linea: &str, macro_: &str) -> Option<String> {
        let resto = linea.strip_prefix(macro_)?;
        let resto = resto.trim_start();
        let dentro = resto.strip_prefix('(')?;
        let fin = dentro.rfind(')')?;
        Some(dentro[..fin].to_string())
    }

    /// El nombre de un array a partir de `Vtx nombre[]` o `Gfx nombre[]`.
    fn nombre_de_array(s: &str, tipo: &str) -> Option<String> {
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
    fn cuerpo_del_array(s: &str) -> Option<&str> {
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
}
