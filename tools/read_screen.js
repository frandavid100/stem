// Los nombres de todo lo que hay en la ventana de Stem, como los pide VoiceOver: uno en cada línea.
// Se usa la biblioteca de accesibilidad de macOS: System Events no da todos los atributos.
ObjC.import('Cocoa')
ObjC.import('ApplicationServices')
ObjC.bindFunction('AXUIElementCreateApplication', ['id', ['int']])
ObjC.bindFunction('AXUIElementCopyAttributeValue', ['int', ['id', 'id', 'id *']])

function get(element, name) {
  const value = Ref()
  return $.AXUIElementCopyAttributeValue(element, $(name), value) === 0 ? value[0] : undefined
}

function run() {
  const pid = Application('System Events').processes.byName('stem').unixId()
  const names = []
  const queue = [get($.AXUIElementCreateApplication(pid), 'AXMainWindow')]
  while (queue.length && names.length < 400) {
    const element = queue.shift()
    if (!element) continue
    for (const name of ['AXTitle', 'AXDescription', 'AXValue']) {
      const text = get(element, name)
      if (text && text.isKindOfClass($.NSString) && text.length) names.push(ObjC.unwrap(text).slice(0, 80))
    }
    const children = get(element, 'AXChildren')
    for (let i = 0; children && i < children.count; i++) queue.push(children.objectAtIndex(i))
  }
  return names.join('\n')
}
