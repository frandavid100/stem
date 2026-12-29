# Stem

Hojas de cálculo para GNOME, compatibles con Excel. Hermana de [Leaf](https://github.com/frandavid100/leaf).
La interfaz es GTK 4 y libadwaita; el motor es [GridCraft](https://github.com/storytold/gridcraft), en una [copia propia](https://github.com/frandavid100/gridcraft/tree/stem) con correcciones, fijada a una revisión en `Cargo.toml`.

**Está en pruebas.** Stem avisa antes de guardar un libro del que perdería algo: texto con varios
formatos en una celda, formas agrupadas, segmentaciones y algunas tablas dinámicas.

- Compilar: `cargo build --release` (hacen falta `libgtk-4-dev` 4.14 y `libadwaita-1-dev` 1.5). Los menús de elemento vienen de [posy-ui](https://github.com/frandavid100/posy-ui), que es privado: si Cargo no puede descargarlo, `CARGO_NET_GIT_FETCH_WITH_CLI=true` usa la sesión de Git.
- Probar: `cargo test --release`.
- Paquete de prueba: `packaging/build-bundle.sh` deja un Flatpak en `dist/`.
- Buscar cierres con archivos reales: `STEM_CHECK=lista.txt stem`, con una ruta por línea.

El código está en `src/` (documento, fórmulas en español, riesgos al guardar), `src/gnome/`
(ventana, barra y diálogos) y `src/gnome/grid/` (la cuadrícula). Los textos van en inglés en el
código y en español en `po/es.po`.
