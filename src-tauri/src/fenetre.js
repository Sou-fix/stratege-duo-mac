// strategeFenetre : hors du launcher Ankama, le client Mac crée la fenêtre du jeu cachée et ne l'affiche jamais.
;(function () {
  try {
    const { app } = require('electron')
    app.on('browser-window-created', (e, w) => {
      w.webContents.once('did-finish-load', () => {
        if (!/D1ElectronLauncher\.html/i.test(w.webContents.getURL())) return
        setTimeout(() => {
          try { if (!w.isDestroyed() && !w.isVisible()) { w.show(); w.focus() } } catch (_) {}
        }, 3000)
      })
    })
  } catch (_) {}
})();
