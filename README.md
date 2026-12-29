# Stem

Hojas de cálculo para GNOME, compatibles con Excel. Hermana de [Leaf](https://github.com/frandavid100/leaf).
La interfaz es GTK 4 y libadwaita; el motor es [GridCraft](https://github.com/storytold/gridcraft), en una [copia propia](https://github.com/frandavid100/gridcraft/tree/stem) con correcciones, fijada a una revisión en `Cargo.toml`.

**Está en pruebas.** Stem avisa antes de guardar un libro del que perdería algo: la contraseña o
alguna segmentación cuya tabla ha cambiado. Lo que no se ha guardado se copia en
`~/.local/state/stem/recovery` (en Flatpak, dentro de `~/.var/app`) y se ofrece en Inicio.

- Compilar: `cargo build --release` (hacen falta `libgtk-4-dev` 4.14, `libadwaita-1-dev` 1.5 y `glib-compile-resources`, de `libglib2.0-dev-bin`). La barra, los menús, la paleta, el historial, el zoom, la búsqueda, los diálogos de cerrar y guardar, el panel lateral, los iconos, la ventana de atajos, «Acerca de» y la traducción vienen de [posy-ui](https://github.com/frandavid100/posy-ui), común con Leaf y Petal.
- Probar: `cargo test --release`.
- Paquete de prueba: `packaging/build-bundle.sh` deja un Flatpak en `dist/`.
- Buscar cierres con archivos reales: `STEM_CHECK=lista.txt stem`, con una ruta por línea.

El código está en `src/` (documento, fórmulas en español, riesgos al guardar), `src/gnome/`
(ventana, barra y diálogos) y `src/gnome/grid/` (la cuadrícula). Los textos van en inglés en el
código y en español en `po/es.po`.
