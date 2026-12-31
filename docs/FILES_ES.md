# Qué conserva Stem y qué no se puede editar todavía

[In English](FILES.md) · Escrito para la versión 0.1.0-alpha.9.

Stem conserva lo que no sabe editar en vez de tirarlo, y avisa cuando sabe que algo se va a perder. Hasta la versión 0.1, trabaja con copias de los archivos importantes.

## Libros de Excel (`.xlsx` y `.xlsm`)

| Parte | Se ve | Se edita | Se conserva al guardar |
| --- | --- | --- | --- |
| Valores, fórmulas y formatos | Sí | Sí | Sí |
| Tablas y filtros | Sí | Sí | Sí |
| Formatos condicionales | Sí | No | Sí |
| Nombres definidos | En las fórmulas | No | Sí |
| Validación de datos, como las listas de valores permitidos | No | No | Sí |
| Notas, enlaces e imágenes | Sí | Sí | Sí |
| Varias letras o colores en una celda | Sí | Solo el texto | Sí |
| Contraseña para abrir | Sí | Sí | Sí |
| Gráficos | Sí | En parte | Sí, salvo que edites el gráfico: [ver más abajo](#editar-un-gráfico) |
| Hojas que son solo un gráfico | Sí | No | Sí |
| Tablas dinámicas | Sí, como se actualizaron por última vez | No | Sí |
| Segmentaciones y escalas de tiempo | Sí | No | Sí. Stem pregunta antes de guardar si se va a perder alguna porque su tabla ha cambiado |
| Formas y cuadros de texto | Sí | Solo su sitio | Sí |
| Formas agrupadas, diagramas, controles de formulario, objetos incrustados | Sí | No | Sí |
| Macros (`.xlsm`) | No | No | Sí, pero no se ejecutan nunca. Una copia guardada como `.xlsx` no las lleva |
| Resultados que dependen de otro libro | Sí, los últimos | No | Sí |

Los datos de Power Query, las conexiones y el XML personalizado no se ven. En los libros que hemos comprobado se conservan.

No se conservan: el historial de un libro compartido, las vistas personalizadas guardadas, las asignaciones XML de una sola celda ni el último orden que se usó para ordenar un rango. Los datos, ya ordenados, sí.

Algunas cosas se ven distintas a propósito, pero no cambian en el archivo: los conjuntos de iconos son puntos de color, las barras de datos son lisas y las filas inmovilizadas acaban en una línea fina.

### Editar un gráfico

Un gráfico que no tocas se guarda como venía. Si cambias algo en él, aunque sea el título, Stem escribe otra vez el gráfico entero y **pierde sin avisar** lo que no sabe editar:

- las barras de error;
- los límites fijos de los ejes y la separación entre columnas;
- la posición de las etiquetas, y las etiquetas cambiadas una a una;
- la letra de sus textos y el sitio de sus partes;
- el 3D: el gráfico pasa a ser plano.

Si un gráfico tiene algo de esto, edita el libro sin cambiar el gráfico, o guarda una copia.

## Otros formatos

| Formato | Abrir | Guardar |
| --- | --- | --- |
| `.csv`, `.tsv` | Sí. Si no cabe en una hoja, Stem dice qué falta y pregunta antes de guardar encima | Sí. Solo los valores de una hoja, con la misma codificación y el mismo separador |
| `.xls` (Excel 97 a 2003) | Sí, con gráficos, imágenes, formas, notas y filtros. Faltan los controles de formulario y las tablas dinámicas | Como copia en otro formato |
| `.xls` de Excel 95 o anterior | No | No |
| `.ods`, `.ots` | Sí. La cabecera dice lo que no se ha podido leer, como algunas formas y formatos condicionales | Como copia en otro formato |
| `.xlsb` | Solo datos y fórmulas | Como copia en otro formato |

Stem nunca guarda encima de un archivo en un formato que no sabe escribir: ofrece una copia.

## Si falta algo

[Cuéntanoslo](https://github.com/frandavid100/stem/issues), si puedes con un libro pequeño con datos inventados. Perder algo sin avisar es el problema que más nos interesa conocer.

Estas tablas salen de abrir y guardar miles de libros públicos y reales y comparar el resultado. No se han comparado con Microsoft Excel.
