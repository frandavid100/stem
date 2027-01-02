# Stem in the Microsoft Store

[Published](https://apps.microsoft.com/detail/9n2dw8qbrzzl) since 2 January 2027. The Store signs MSIX packages itself, free of charge, so
Windows shows no warning when installing them. It follows
[the package of Leaf](https://github.com/frandavid100/leaf/blob/main/docs/MICROSOFT_STORE.md).

## Package

[package_msix.ps1](../tools/package_msix.ps1) wraps the portable ZIP of an already tested
[Windows build](WINDOWS.md) without rebuilding it. [test_msix.ps1](../tools/test_msix.ps1) installs
the result with a throwaway certificate, opens a workbook as Windows does, types, saves, prints and
uninstalls. [The workflow](../.github/workflows/microsoft-store.yml) also runs the Windows App
Certification Kit.

- `packaging/microsoft-store/identity.json` holds the values of **Product identity** in Partner
  Center. They are public and must match exactly. The publisher is the one of Leaf.
- **Stem Spreadsheets** was reserved on 31 December 2026, with the Store ID `9N2DW8QBRZZL` and the
  package family name `davidprieto.StemSpreadsheets_3hq3e5fv1z2fj`. The reservation lapses after
  three months without a submission. The Start menu shows this name; inside, the app is still Stem.
- Store versions are four numbers that always grow: alpha.7-windows.1 is 1.0.71.0 and
  beta.1-windows.1 is 1.0.10011.0. Release candidates add 20000 and final versions 30000, so 0.1.0
  is 1.0.30001.0 and 0.1.1 is 1.0.30011.0. From 0.2 on, the second number is
  that of Stem: 0.2.0-beta.2-windows.1 is 1.2.10021.0.
- Settings and recovery copies are in the private folder of the package
  (`%LOCALAPPDATA%\Packages\…\LocalCache`). Windows deletes them when Stem is uninstalled.
- `tools/store_logos.sh` draws the logos from the icon of Stem.
- The pictures come from the [Windows build](../.github/workflows/windows.yml), in both languages.

## Updates

Run the workflow on main with the `run_id` of the new Windows build and `send`. When every check
passes, [send_to_store.py](../tools/send_to_store.py) sends the package to certification, and the
Store publishes it when Microsoft approves it. Without `run_id` it only checks the access.

- First write "What's new in this version" in `packaging/microsoft-store/news.json`, and review
  [the listing](../packaging/microsoft-store/listing.md): its description and features are sent
  too. The pictures stay as they are.
- It stops if an update is already in progress. An update started this way must not be edited in
  Partner Center: delete it there and send it again.
- The secrets `AZURE_AD_TENANT_ID`, `AZURE_AD_APPLICATION_CLIENT_ID` and
  `AZURE_AD_APPLICATION_SECRET` belong to the application with the role Manager (Windows) in
  Partner Center, the same one as Leaf. The last one expires: create another key there.

## First submission, step by step

In [Partner Center](https://aka.ms/submitwindowsapp), open **Stem Spreadsheets** and start a
submission. The screens come in this order. Leave as it is anything not mentioned here.

1. **Pricing and availability**: all markets, free.
2. **Properties**
   - **Category**: Productivity.
   - **Privacy policy URL**: https://github.com/frandavid100/stem/blob/main/docs/PRIVACY.md. It is
     required even though Stem collects nothing.
   - **Website**: https://frandavid100.github.io/posy/stem.html
   - **Support contact info**: https://github.com/frandavid100/stem/issues
3. **Age ratings**: a productivity app, with no violence, sex, drugs, gambling or purchases. Users
   don't talk to each other, and it doesn't share the location or personal data.
4. **Packages**: the `.msix` file. The Store signs it. Only for Windows 10 and 11 on the desktop.
5. **Store listings**, in English and Spanish: [the texts](../packaging/microsoft-store/listing.md),
   the four pictures of each language, in order, and `packaging/microsoft-store/icon-300.png` as the
   300 × 300 logo.
   - **Additional license terms**: https://github.com/frandavid100/stem/blob/main/LICENSE, so that
     GPL-3.0-or-later applies instead of Microsoft's standard terms.
   - **Copyright and trademark info**: David Prieto. GPL-3.0-or-later.
6. **Submission options**
   - **Restricted capabilities**, reason for `runFullTrust`: “Stem is a desktop spreadsheet app built
     with GTK. It is a Win32 program and needs full trust to run and to open and save the workbooks
     the user chooses.”
   - **Notes for certification**: “Stem needs no account and no Internet connection. To try it, start
     it, type =6*7 in a cell, press Enter and save with Ctrl+S. It is a beta, as the description says.”

The Store asks for a complete program and a listing that tells its limits. It has no label for test
versions: while Stem is in beta, the description says so. Search terms are seven at most, without
other products' names.
