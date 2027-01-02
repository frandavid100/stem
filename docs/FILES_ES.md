# Qué conserva Stem y qué no se puede editar todavía

[In English](FILES.md) · Escrito para la versión 0.2.0-beta.1, en Linux. En Windows y Mac, mira [la página de la 0.1](https://github.com/frandavid100/stem/blob/v0.1.0-beta.4/docs/FILES_ES.md).

Stem conserva lo que no sabe editar en vez de tirarlo, y avisa cuando sabe que algo se va a perder. Mientras Stem esté en fase beta, trabaja con copias de los archivos importantes.

## Libros de Excel (`.xlsx` y `.xlsm`)

| Parte | Se ve | Se edita | Se conserva al guardar |
| --- | --- | --- | --- |
| Valores, fórmulas y formatos | Sí | Sí | Sí |
| Tablas y filtros | Sí | Sí | Sí |
| Filas y columnas agrupadas, y subtotales | Sí | Sí | Sí |
| Reglas de color (formato condicional) | Sí | Crearlas, cambiarlas y quitarlas. No se puede cambiar su orden ni elegir un color que no esté en la lista; las del archivo conservan el suyo | Sí |
| Nombres de celdas | En el panel lateral, el cuadro de nombres y las fórmulas | Sí | Sí |
| Nombres de fórmulas y constantes | En las fórmulas | No | Sí |
| Hojas protegidas | Sí | Ponerles o quitarles la protección, y elegir qué celdas se pueden cambiar. Los rangos que Excel deja abiertos siguen abiertos, pero no se enseñan al cambiarla | Sí |
| Valores permitidos en una celda, como las listas desplegables | Sí | Sí | Sí |
| Notas, enlaces e imágenes | Sí | Sí | Sí |
| Comentarios con respuestas | En el panel de revisión | Responder, eliminarlos y darlos por resueltos | Sí |
| Varias letras o colores en una celda | Sí | Solo el texto: la letra, el color, el superíndice y el subíndice se cambian en toda la celda | Sí |
| Página, márgenes, encabezados y zonas de impresión | Al preparar la página, imprimir y exportar a PDF | Sí, menos la letra de los encabezados y los que solo van en la primera página o en las pares | Sí |
| Contraseña para abrir | Sí | Sí | Sí |
| Gráficos | Sí | En parte | Sí, también si lo editas: [ver más abajo](#editar-un-gráfico) |
| Hojas que son solo un gráfico | Sí | No | Sí |
| Tablas dinámicas | Sí, como se actualizaron por última vez | No | Sí |
| Segmentaciones y escalas de tiempo | Sí, con lo que está elegido | No | Sí. Stem pregunta antes de guardar si se va a perder alguna porque su tabla tiene valores nuevos u otro origen |
| Formas y cuadros de texto | Sí | Insertarlos y cambiar su sitio, texto, letra, relleno y contorno. La letra se cambia en todo el texto a la vez | Sí |
| Textos decorativos (WordArt), dibujos a mano, iconos y ecuaciones | Sí | Solo su sitio | Sí |
| Formas agrupadas, diagramas, controles de formulario y objetos incrustados | Sí | No | Sí |
| Macros (`.xlsm`) | No | No | Sí, pero no se ejecutan nunca. Una copia guardada como `.xlsx` no las lleva |
| Datos traídos de otros archivos con Stem | Sí, en su tabla | Sí: actualizarlos, cambiar de dónde salen y elegir qué filas y columnas se traen | Sí |
| Resultados que dependen de otro libro | Sí, los últimos | No | Sí |

Las consultas de Power Query hechas en Excel se pueden actualizar si Stem sabe hacer todos sus pasos, y avisa cuando no sabe. No se ven esos pasos, ni las conexiones ni el XML personalizado. En los libros que hemos comprobado se conserva todo. Las consultas que se hacen en Stem van en el libro, pero en Excel solo se ve la tabla con los datos.

No se conservan: el historial de un libro compartido, las vistas personalizadas guardadas, las asignaciones XML de una sola celda ni el último orden que se usó para ordenar un rango. Los datos, ya ordenados, sí.

Algunas cosas se ven distintas a propósito, pero no cambian en el archivo: los conjuntos de iconos son puntos de color, las barras de datos son lisas y las filas inmovilizadas acaban en una línea fina.

### Editar un gráfico

Un gráfico que no tocas se guarda como venía. Si cambias algo en él, Stem cambia solo eso: los límites de los ejes, la separación entre columnas, las etiquetas, la letra, el sitio de cada parte, el 3D y las barras de error siguen como estaban, en la pantalla y en el archivo.

Si cambias el tipo de gráfico, pierde lo que el tipo nuevo no puede tener: uno circular no tiene ejes ni barras de error, y uno en 3D pasa a ser plano.

## Otros formatos

| Formato | Abrir | Guardar |
| --- | --- | --- |
| `.csv`, `.tsv` | Sí. Si no cabe en una hoja, Stem dice qué falta y pregunta antes de guardar encima | Sí. Solo los valores de una hoja, con la misma codificación y el mismo separador |
| `.xls` (Excel 97 a 2003) | Sí, con gráficos, imágenes, formas, controles de formulario, tablas dinámicas, formatos condicionales, notas, filtros y fórmulas a otros libros. Faltan las tablas dinámicas con elementos agrupados o calculados | Como copia en otro formato |
| `.xls` de Excel 95 o anterior | No | No |
| `.ods`, `.ots` | Sí. La cabecera dice lo que no se ha podido leer, como algunos formatos condicionales y nombres de otros libros | Como copia en otro formato |
| `.xlsb` | Solo datos y fórmulas | Como copia en otro formato |

Stem nunca guarda encima de un archivo en un formato que no sabe escribir: ofrece una copia.

## Si falta algo

[Cuéntanoslo](https://github.com/frandavid100/stem/issues), si puedes con un libro pequeño con datos inventados. Perder algo sin avisar es el problema que más nos interesa conocer.

Estas tablas salen de abrir y guardar miles de libros públicos y reales y comparar el resultado. No se han comparado con Microsoft Excel.
