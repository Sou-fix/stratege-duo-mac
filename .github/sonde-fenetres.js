// Sonde de test (CI uniquement) : placée en tête du preloader.js du client pour tracer l'état des fenêtres.
;(function () {
  try {
    const { app, BrowserWindow, screen } = require('electron')
    const log = m => console.log('SONDE ' + m)
    const nom = w => w.webContents.getURL().split('/').pop()
    const etat = () => BrowserWindow.getAllWindows().map(w => JSON.stringify({
      id: w.id, titre: w.getTitle(), url: nom(w), visible: w.isVisible(), mini: w.isMinimized(), pos: w.getBounds()
    })).join(' ')
    app.on('browser-window-created', (e, w) => {
      const id = w.id
      log('creee ' + id)
      for (const ev of ['ready-to-show', 'show', 'hide', 'closed', 'unresponsive']) w.on(ev, () => log(ev + ' ' + id))
      w.webContents.on('did-finish-load', () => log('chargee ' + id + ' ' + nom(w)))
      w.webContents.on('did-fail-load', (e2, c, d, u) => log('echec ' + id + ' ' + d + ' ' + u))
      w.webContents.on('plugin-crashed', (e2, n) => log('plugin plante ' + n))
    })
    app.on('ready', () => {
      log('ecrans ' + JSON.stringify(screen.getAllDisplays().map(d => d.bounds)))
      setTimeout(() => log('t60 ' + etat()), 60000)
      setTimeout(() => {
        BrowserWindow.getAllWindows().filter(w => !/Chat|Console/.test(nom(w))).forEach(w => { w.show(); w.focus() })
        log('apres-show ' + etat())
      }, 70000)
    })
  } catch (e) { console.log('SONDE erreur ' + e) }
})();
