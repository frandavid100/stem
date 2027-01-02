# What Stem keeps and what you can't edit yet

[En español](FILES_ES.md) · Written for 0.2.0-beta.2, on Linux. On Windows and Mac, see [the page for 0.1](https://github.com/frandavid100/stem/blob/v0.1.0-beta.4/docs/FILES.md).

Stem keeps what it can't edit instead of throwing it away, and warns you when it knows that something will be lost. While Stem is in beta, work on copies of important files.

## Excel workbooks (`.xlsx` and `.xlsm`)

| Part | Shown | Edited | Kept when saving |
| --- | --- | --- | --- |
| Values, formulas and formats | Yes | Yes | Yes |
| Tables and filters | Yes | Yes | Yes |
| Grouped rows and columns, and subtotals | Yes | Yes | Yes |
| Color rules (conditional formatting) | Yes | Creating, changing and removing them. You can't change their order or choose a color outside the list; the rules of a file keep their own | Yes |
| Names of cells | In the sidebar, the name box and formulas | Yes | Yes |
| Names of formulas and constants | In formulas | No | Yes |
| Protected sheets | Yes | Protecting and unprotecting them, and choosing which cells can be changed. The ranges that Excel leaves open stay open, but are not shown when you change it | Yes |
| Allowed values in a cell, such as drop-down lists | Yes | Yes | Yes |
| Notes, links and images | Yes | Yes | Yes |
| Comments with replies | In the review panel | Replying, deleting and resolving them | Yes |
| Several fonts or colors in one cell | Yes | Only the text: font, color, superscript and subscript change for the whole cell | Yes |
| Page, margins, headers and print areas | When you set up the page, print or export as PDF | Yes, except the font of the headers and those only for the first or even pages | Yes |
| Password to open | Yes | Yes | Yes |
| Charts | Yes | In part | Yes, also when you edit the chart: [see below](#editing-a-chart) |
| Sheets that are only a chart | Yes | No | Yes |
| Pivot tables | Yes, as last updated | No | Yes |
| Slicers and timelines | Yes, with what is chosen in them | No | Yes. Stem asks before saving if one would be lost because its table has new values or another source |
| Shapes and text boxes | Yes | Inserting them, and changing their place, text, font, fill and outline. The font changes for the whole text at once | Yes |
| WordArt, ink drawings, icons and equations | Yes | Only their place | Yes |
| Grouped shapes, diagrams, form controls and embedded objects | Yes | No | Yes |
| Macros (`.xlsm`) | No | No | Yes, but they never run. A copy saved as `.xlsx` doesn't have them |
| Data brought from other files with Stem | Yes, in its table | Yes: updating it, changing where it comes from, and the rows and columns to bring | Yes |
| Results that depend on another workbook | Yes, the last ones | No | Yes |

Power Query queries made in Excel can be updated when Stem knows all their steps, and it tells you when it doesn't. Their steps are not shown, and neither are connections and custom XML. In the workbooks we checked, all of them were kept. Queries made in Stem are saved in the workbook, but Excel only shows the table with the data.

These are not kept: the history of a shared workbook, saved custom views, XML maps of single cells and the order last used to sort a range. The data itself, already sorted, is.

Some things look different on purpose, but don't change in the file: icon sets are colored dots, data bars are plain, and frozen rows end in a thin line.

### Editing a chart

A chart you don't touch is saved as it came. If you change something in it, Stem changes only that: axis limits, the gap between columns, labels, fonts, the place of each part, 3D and error bars stay as they were, on the screen and in the file.

If you change the type of a chart, it loses what the new type can't have: a pie has no axes or error bars, and a 3D chart becomes flat.

## Other formats

| Format | Open | Save |
| --- | --- | --- |
| `.csv`, `.tsv` | Yes. If it doesn't fit in a sheet, Stem says what is missing and asks before saving over it | Yes. Only the values of one sheet, with the same encoding and separator |
| `.xls` (Excel 97 to 2003) | Yes, with charts, images, shapes, form controls, pivot tables, conditional formats, notes, filters and formulas to other workbooks. Pivot tables with grouped or calculated items are missing | As a copy in another format |
| `.xls` from Excel 95 or earlier | No | No |
| `.ods`, `.ots` | Yes. The header bar says what could not be read, such as a few conditional formats and names of other workbooks | As a copy in another format |
| `.xlsb` | Data and formulas only | As a copy in another format |

Stem never saves over a file in a format it can't write: it offers a copy.

## If something goes missing

[Tell us](https://github.com/frandavid100/stem/issues), with a small workbook with made-up data if you can. Losing something without a warning is the kind of problem we most want to know about.

These tables come from opening and saving thousands of public and real workbooks and comparing the results. They have not been compared with Microsoft Excel.
