# Stem in the Microsoft Store

**Not sent yet: this is the preparation.** The Store signs MSIX packages itself, free of charge, so
Windows shows no warning when installing them. It follows
[the package of Leaf](https://github.com/frandavid100/leaf/blob/main/docs/MICROSOFT_STORE.md).

## Package

[package_msix.ps1](../tools/package_msix.ps1) wraps the portable ZIP of an already tested
[Windows build](WINDOWS.md) without rebuilding it. [test_msix.ps1](../tools/test_msix.ps1) installs
the result with a throwaway certificate, opens a workbook as Windows does, types, saves, prints and
uninstalls. [The workflow](../.github/workflows/microsoft-store.yml) also runs the Windows App
Certification Kit. It publishes nothing.

- `packaging/microsoft-store/identity.json` holds the values of **Product identity** in Partner
  Center. They are public and must match exactly. The publisher is the one of Leaf.
- **Stem Spreadsheets** was reserved on 31 December 2026, with the Store ID `9N2DW8QBRZZL` and the
  package family name `davidprieto.StemSpreadsheets_3hq3e5fv1z2fj`. The reservation lapses after
  three months without a submission. The Start menu shows this name; inside, the app is still Stem.
- Store versions are four numbers that always grow: alpha.7-windows.1 is 1.0.71.0 and
  beta.1-windows.1 is 1.0.10011.0. A final version still needs its own rule.
- Settings and recovery copies are in the private folder of the package
  (`%LOCALAPPDATA%\Packages\…\LocalCache`). Windows deletes them when Stem is uninstalled.
- `tools/store_logos.sh` draws the logos from the icon of Stem.

## Submission

- **Listing**: [text in English and Spanish](../packaging/microsoft-store/listing.md).
- **Reason for `runFullTrust`**: “Stem is a desktop spreadsheet app built with GTK. It is a Win32
  program and needs full trust to run and to open and save the workbooks the user chooses.”
- **Privacy policy**: [PRIVACY.md](PRIVACY.md). It is required even though Stem collects nothing.
- **License**: GPL-3.0-or-later. Enter the address of [LICENSE](../LICENSE) as the additional license
  terms, so that it applies instead of Microsoft's standard terms.
- **Support contact**: https://github.com/frandavid100/stem/issues
- **Category**: Productivity. **Price**: free.
- The Store policies ask for a complete and stable program, so the plan is to send it with the beta.
