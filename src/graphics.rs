//! Con qué se dibuja la ventana. Como en Leaf (`src/graphics.rs`).
use std::path::Path;

/// Si no hay tarjeta gráfica, dibuja GTK por sí mismo, sin cargar OpenGL. Lo que el usuario haya
/// elegido en estas variables se queda. Hay que llamarla antes de que haya otro hilo.
pub fn choose_renderer() {
    let set = |name| std::env::var_os(name).is_some();
    if !cfg!(target_os = "linux") || ["GDK_DEBUG", "GDK_DISABLE", "GDK_GL"].into_iter().any(set) {
        return;
    }
    let software = match std::env::var_os("GSK_RENDERER") {
        Some(chosen) => chosen == "cairo",
        None => !has_card(Path::new("/dev"), Path::new("/sys")),
    };
    if !software {
        return;
    }
    let (name, value) = if gtk::minor_version() >= 16 { ("GDK_DISABLE", "gl,vulkan") } else { ("GDK_DEBUG", "gl-disable,vulkan-disable") };
    // SAFETY: se llama al empezar, antes de que haya otro hilo.
    unsafe {
        std::env::set_var("GSK_RENDERER", "cairo");
        std::env::set_var(name, value);
    }
}

/// Si dibuja GTK por sí mismo, sin OpenGL ni Vulkan.
pub fn draws_itself() -> bool {
    std::env::var_os("GSK_RENDERER").is_some_and(|chosen| chosen == "cairo")
}

/// Las barras, cuando dibuja GTK por sí mismo. Al redibujar solo lo que hay bajo una sombra, sin
/// tocar lo que la echa, GTK no la pinta (`gsk_outset_shadow_node_draw`), y la de las barras se
/// perdía al desplazarse. Aquí la línea va dentro de la barra. Redibujar siempre la ventana entera
/// (`GSK_DEBUG=full-redraw`) también lo arregla, pero desplazarse gasta el triple de procesador.
pub const BARS: &str = "
toolbarview > .top-bar.raised { box-shadow: inset 0 -1px @headerbar_shade_color; }
toolbarview > .bottom-bar.raised { box-shadow: inset 0 1px @headerbar_shade_color; }
";

/// La misma línea con menos puntos, o nada si no merece la pena. De los puntos seguidos que caen en
/// la misma franja de `step` de ancho se quedan el primero, el más alto, el más bajo y el último, en
/// su orden: lo que se ve es igual.
pub fn thin(pts: &[[f32; 2]], step: f32) -> Option<Vec<[f32; 2]>> {
    if pts.len() < 500 {
        return None;
    }
    let mut thinned = Vec::with_capacity(2000);
    for strip in pts.chunk_by(|a, b| (a[0] / step).floor() == (b[0] / step).floor()) {
        let by_height = |a: &usize, b: &usize| strip[*a][1].total_cmp(&strip[*b][1]);
        let (low, high) = ((0..strip.len()).min_by(by_height)?, (0..strip.len()).max_by(by_height)?);
        let mut keep = [0, low.min(high), low.max(high), strip.len() - 1].to_vec();
        keep.dedup();
        thinned.extend(keep.into_iter().map(|i| strip[i]));
    }
    (thinned.len() * 2 < pts.len()).then_some(thinned)
}

/// Si el sistema ofrece una tarjeta gráfica, en `dev` (`/dev`) y `sys` (`/sys`). Sin ella, OpenGL
/// lo hace el procesador: cargarlo ocupa más de 100 MB y tarda medio segundo.
fn has_card(dev: &Path, sys: &Path) -> bool {
    // Los controladores que no usan la interfaz común del núcleo.
    let own = ["nvidiactl", "nvidia0", "dxg", "kgsl-3d0", "mali0", "pvr_sync"];
    own.iter().any(|name| dev.join(name).exists()) || common_card(dev, sys)
}

fn common_card(dev: &Path, sys: &Path) -> bool {
    let Ok(nodes) = std::fs::read_dir(dev.join("dri")) else { return false };
    nodes.flatten().filter(|node| node.file_name().to_string_lossy().starts_with("renderD")).any(|node| {
        let device = sys.join("class/drm").join(node.file_name()).join("device");
        let driver = std::fs::read_link(device.join("driver")).unwrap_or_default();
        !driver.to_string_lossy().contains("virtio") || virtual_card_draws(sys)
    })
}

/// La pantalla de una máquina virtual parece una tarjeta aunque el equipo no le preste ninguna: lo
/// dice la primera de sus características.
fn virtual_card_draws(sys: &Path) -> bool {
    let Ok(cards) = std::fs::read_dir(sys.join("bus/virtio/drivers/virtio_gpu")) else { return true };
    let features: Vec<String> = cards.flatten().filter_map(|card| std::fs::read_to_string(card.path().join("features")).ok()).collect();
    features.is_empty() || features.iter().any(|f| f.starts_with('1'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_keeps_its_peaks_with_fewer_points() {
        let mut pts: Vec<[f32; 2]> = (0..20_000).map(|i| [i as f32 * 0.02, (i % 7) as f32]).collect();
        pts[9_999][1] = 90.0;
        pts[12_345][1] = -90.0;
        let thinned = thin(&pts, 0.5).expect("sobran puntos");
        assert!(thinned.len() <= 4 * 801, "{}", thinned.len());
        assert_eq!((thinned[0], thinned.last()), (pts[0], pts.last()));
        assert!(thinned.contains(&pts[9_999]) && thinned.contains(&pts[12_345]));
        assert!(thinned.is_sorted_by(|a, b| a[0] <= b[0]), "siguen en orden");
        // Un hueco, o un punto por franja, se queda como está.
        assert_eq!(thin(&pts[..400], 0.5), None);
        assert_eq!(thin(&pts, 0.01), None);
    }

    #[test]
    fn a_virtual_screen_without_acceleration_is_no_card() {
        let root = std::env::temp_dir().join(format!("stem-graphics-{}", std::process::id()));
        let (dev, sys) = (root.join("dev"), root.join("sys"));
        std::fs::create_dir_all(dev.join("dri")).unwrap();
        std::fs::write(dev.join("dri/card0"), "").unwrap();
        assert!(!has_card(&dev, &sys), "una pantalla sola no dibuja");
        std::fs::write(dev.join("dri/renderD128"), "").unwrap();
        assert!(has_card(&dev, &sys), "una tarjeta desconocida cuenta");

        #[cfg(unix)]
        {
            let card = sys.join("bus/virtio/drivers/virtio_gpu/virtio0");
            std::fs::create_dir_all(&card).unwrap();
            let device = sys.join("class/drm/renderD128/device");
            std::fs::create_dir_all(&device).unwrap();
            std::os::unix::fs::symlink("../drivers/virtio-pci", device.join("driver")).unwrap();
            for (features, draws) in [("0110", false), ("1110", true)] {
                std::fs::write(card.join("features"), features).unwrap();
                assert_eq!(has_card(&dev, &sys), draws, "{features}");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
