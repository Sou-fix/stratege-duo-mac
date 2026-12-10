// Launcher Stratège Duo (macOS) — Tauri v2.
// Mêmes liens CDN que le launcher Windows : dofus1.50.zip (1re installation), updates.zip + version.txt (mises à jour).
// Rien de Windows n'est repris (preloader.js, mms.cfg, Dofus.exe) : seul resources/app/retroclient/** est extrait.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

mod cytrus;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

const CDN: &str = "https://cdn.stratege-duo.online/updater/";
const HOTE_JEU: &str = "game.stratege-duo.online";
const UA: &str = "StrategeDuoMac/1.0";
const PORT_AUTOLOGIN: u16 = 8765;
const PREFIXE_OK: &str = "resources/app/retroclient/";
const MMS: &str = "EnableInsecureLocalWithFileSystem = 1\nAutoUpdateDisable = 1\nEOLUninstallDisable = 1\n";

fn url_version() -> String { format!("{CDN}version.txt") }
fn url_updates() -> String { format!("{CDN}updates.zip") }
fn url_client() -> String { format!("{CDN}dofus1.50.zip") }

// ------------------------------------------------------------------ chemins
fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| ".".into()))
}
fn racine() -> PathBuf { home().join("Library/Application Support/Stratege Duo") }
fn app_path() -> PathBuf { racine().join("Dofus Retro.app") }
fn dossier_app() -> PathBuf { app_path().join("Contents/Resources/app") }
fn exe_app() -> PathBuf { app_path().join("Contents/MacOS/Dofus Retro") }
fn version_locale_path() -> PathBuf { racine().join("version.txt") } // même nom que côté Windows
fn donnees_flash() -> PathBuf { home().join("Library/Application Support/Dofus Retro/Pepper Data/Shockwave Flash") }

fn retroclient_present() -> bool {
    let rc = dossier_app().join("retroclient");
    rc.join("loader.swf").is_file() && rc.join("clips").is_dir()
}

fn trouver_coquille() -> Option<String> {
    [PathBuf::from("/Applications/Dofus Retro.app"), home().join("Applications/Dofus Retro.app")]
        .into_iter()
        .find(|p| p.join("Contents/MacOS/Dofus Retro").is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

// ------------------------------------------------------------------ progression
#[derive(Serialize, Clone)]
struct Progression {
    etape: String,
    pct: f64, // -1 = indéterminé
}

/// Mode test automatique (variable STRATEGE_DIAG) : installe puis lance le jeu sans clic et trace chaque étape.
fn diag() -> bool { std::env::var_os("STRATEGE_DIAG").is_some() }

fn emettre(app: &AppHandle, etape: &str, pct: f64) {
    if diag() {
        static DERNIERE: Mutex<String> = Mutex::new(String::new());
        let mut d = DERNIERE.lock().unwrap();
        if *d != etape { eprintln!("DIAG étape: {etape}"); *d = etape.to_string(); }
    }
    let _ = app.emit("progression", Progression { etape: etape.to_string(), pct });
}

// ------------------------------------------------------------------ réseau
fn client_http() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent(UA)
        .connect_timeout(Duration::from_secs(30))
        .timeout(None)
        .build()
        .map_err(|e| e.to_string())
}

fn version_distante() -> Result<String, String> {
    let c = reqwest::blocking::Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|e| e.to_string())?;
    let t = c.get(url_version()).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?
        .text().map_err(|e| e.to_string())?;
    Ok(t.trim().to_string())
}

fn version_locale() -> Option<String> {
    fs::read_to_string(version_locale_path()).ok().map(|s| s.trim().to_string())
}

fn telecharger(app: &AppHandle, url: &str, dest: &Path, etape: &str) -> Result<(), String> {
    let mut r = client_http()?.get(url).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let total = r.content_length().unwrap_or(0);
    let mut f = fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    let (mut lu, mut dernier) = (0u64, Instant::now());
    loop {
        let n = r.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 { break; }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        lu += n as u64;
        if dernier.elapsed() > Duration::from_millis(150) {
            dernier = Instant::now();
            emettre(app, etape, if total > 0 { lu as f64 * 100.0 / total as f64 } else { -1.0 });
        }
    }
    emettre(app, etape, 100.0);
    Ok(())
}

/// Extraction filtrée et sûre : seul resources/app/retroclient/** est appliqué, sans « .. » ni chemin absolu.
fn extraire_filtre(app: &AppHandle, zip_path: &Path, dest: &Path, etape: &str) -> Result<usize, String> {
    let mut archive = zip::ZipArchive::new(fs::File::open(zip_path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let total = archive.len();
    let mut n = 0usize;
    let mut dernier = Instant::now();
    for i in 0..total {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let nom = f.name().replace('\\', "/");
        if f.is_dir() || !nom.starts_with(PREFIXE_OK) { continue; }
        if f.enclosed_name().is_none() { continue; } // chemin dangereux
        let cible = dest.join(&nom["resources/app/".len()..]);
        if let Some(p) = cible.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        let mut out = fs::File::create(&cible).map_err(|e| e.to_string())?;
        std::io::copy(&mut f, &mut out).map_err(|e| e.to_string())?;
        n += 1;
        if dernier.elapsed() > Duration::from_millis(150) {
            dernier = Instant::now();
            emettre(app, etape, i as f64 * 100.0 / total as f64);
        }
    }
    emettre(app, etape, 100.0);
    Ok(n)
}

// ------------------------------------------------------------------ installation / mise à jour
fn installer_retroclient(app: &AppHandle) -> Result<(), String> {
    let tmp = std::env::temp_dir().join("stratege-dofus1.50.zip");
    telecharger(app, &url_client(), &tmp, "Téléchargement du jeu (≈ 550 Mo)")?;
    let n = extraire_filtre(app, &tmp, &dossier_app(), "Installation des fichiers du jeu")?;
    if diag() { eprintln!("DIAG fichiers du client extraits: {n}"); }
    let _ = fs::remove_file(&tmp);
    Ok(())
}

fn mettre_a_jour_interne(app: &AppHandle, force: bool) -> Result<bool, String> {
    let distante = match version_distante() {
        Ok(v) => v,
        Err(_) => return Ok(false), // réseau coupé : on joue avec ce qu'on a
    };
    if !force && version_locale().as_deref() == Some(distante.as_str()) { return Ok(false); }
    let tmp = std::env::temp_dir().join("stratege-updates.zip");
    telecharger(app, &url_updates(), &tmp, "Mise à jour du jeu")?;
    let n = extraire_filtre(app, &tmp, &dossier_app(), "Application de la mise à jour")?;
    if diag() { eprintln!("DIAG fichiers de mise à jour extraits: {n}"); }
    let _ = fs::remove_file(&tmp);
    fs::create_dir_all(racine()).map_err(|e| e.to_string())?;
    fs::write(version_locale_path(), &distante).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(target_os = "macos")]
fn copier_coquille(src: &str, dst: &Path) -> Result<(), String> {
    let s = Command::new("ditto").arg(src).arg(dst).status().map_err(|e| e.to_string())?;
    if s.success() { Ok(()) } else { Err("copie de Dofus Retro.app impossible".into()) }
}
#[cfg(not(target_os = "macos"))]
fn copier_coquille(_src: &str, _dst: &Path) -> Result<(), String> {
    Err("réservé à macOS".into())
}

/// App non notarisée : retire la quarantaine et signe ad hoc (obligatoire sur Apple Silicon).
fn preparer_gatekeeper() {
    let app = app_path();
    let _ = Command::new("xattr").args(["-dr", "com.apple.quarantine"]).arg(&app).status();
    let _ = Command::new("codesign").args(["--force", "--deep", "--sign", "-"]).arg(&app).status();
}

fn preparer_flash() {
    // Équivalent Mac du correctif Windows « Stockage local » : chemin à confirmer au premier essai.
    let sys = donnees_flash().join("System");
    if fs::create_dir_all(&sys).is_ok() {
        let mms = sys.join("mms.cfg");
        if fs::read_to_string(&mms).map(|s| s != MMS).unwrap_or(true) {
            let _ = fs::write(mms, MMS);
        }
    }
    autoriser_stockage_local();
}

/// Évite la boîte Flash « Local Storage » : dépose le réglage « toujours autoriser » fourni avec le client.
fn autoriser_stockage_local() {
    let Ok(reglage) = fs::read(dossier_app().join("flashsettingslocalhost.sol")) else { return };
    let partages = donnees_flash().join("WritableRoot/#SharedObjects");
    let _ = fs::create_dir_all(&partages);
    // Flash range ses données dans un sous-dossier au nom aléatoire : on réutilise l'existant, sinon on le crée.
    let mut dossiers: Vec<PathBuf> = fs::read_dir(&partages)
        .map(|l| l.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    if dossiers.is_empty() { dossiers.push(partages.join("STRTGDUO")); }
    for d in dossiers {
        let local = d.join("macromedia.com/support/flashplayer/sys/#local");
        if fs::create_dir_all(&local).is_ok() { let _ = fs::write(local.join("settings.sol"), &reglage); }
    }
}

/// Ajoute en tête du preloader.js du client le code qui affiche la fenêtre du jeu (une seule fois).
fn preparer_fenetre() -> Result<(), String> {
    let p = dossier_app().join("preloader.js");
    let actuel = fs::read_to_string(&p).map_err(|e| format!("preloader.js illisible : {e}"))?;
    if actuel.contains("strategeFenetre") { return Ok(()); }
    let nouveau = format!("{}\n{}", include_str!("fenetre.js"), actuel.trim_start_matches('\u{feff}'));
    fs::write(&p, nouveau).map_err(|e| format!("preloader.js non modifiable : {e}"))
}

// ------------------------------------------------------------------ autologin 127.0.0.1:8765
static SERVEUR_ACTIF: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

fn encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{:02X}", b)),
        }
    }
    o
}

const POLICY: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><cross-domain-policy>\
<site-control permitted-cross-domain-policies=\"all\"/>\
<allow-access-from domain=\"*\" to-ports=\"*\" secure=\"false\"/></cross-domain-policy>";

fn repondre(mut s: TcpStream, code: &str, ctype: &str, corps: &str) {
    let r = format!(
        "HTTP/1.1 {code}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{corps}",
        corps.len()
    );
    let _ = s.write_all(r.as_bytes());
}

fn demarrer_autologin(login: &str, mdp: &str, hote: &str) -> Result<(), String> {
    // Arrête l'éventuel serveur précédent (rejouer sans fermer le launcher).
    if let Some(old) = SERVEUR_ACTIF.lock().unwrap().take() { old.store(true, Ordering::SeqCst); std::thread::sleep(Duration::from_millis(300)); }
    let ecoute = TcpListener::bind(("127.0.0.1", PORT_AUTOLOGIN))
        .map_err(|_| "Le port 8765 est occupé (un autre launcher est ouvert ?)".to_string())?;
    ecoute.set_nonblocking(true).map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    *SERVEUR_ACTIF.lock().unwrap() = Some(stop.clone());
    let corps = format!("login={}&password={}&host={}", encode(login), encode(mdp), encode(hote));
    let services = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        let fin = Instant::now() + Duration::from_secs(3600);
        let mut grace: Option<Instant> = None;
        while !stop.load(Ordering::SeqCst) && Instant::now() < fin {
            if services.load(Ordering::SeqCst) >= 50 {
                let g = *grace.get_or_insert_with(|| Instant::now() + Duration::from_secs(2));
                if Instant::now() > g { break; }
            }
            match ecoute.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let chemin = req.split_whitespace().nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
                    if diag() { eprintln!("DIAG autologin requête: {chemin}"); }
                    if chemin == "/crossdomain.xml" {
                        repondre(s, "200 OK", "text/x-cross-domain-policy", POLICY);
                    } else if chemin == "/autologin" && services.load(Ordering::SeqCst) < 50 {
                        services.fetch_add(1, Ordering::SeqCst);
                        repondre(s, "200 OK", "application/x-www-form-urlencoded; charset=utf-8", &corps);
                    } else {
                        repondre(s, "404 Not Found", "text/plain", "");
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    });
    Ok(())
}

// ------------------------------------------------------------------ Trousseau / dialogues macOS
#[cfg(target_os = "macos")]
fn osa(script: &str) -> Option<String> {
    let o = Command::new("osascript").args(["-e", script]).output().ok()?;
    if o.status.success() { Some(String::from_utf8_lossy(&o.stdout).trim().to_string()) } else { None }
}
#[cfg(not(target_os = "macos"))]
fn osa(_s: &str) -> Option<String> { None }

// ------------------------------------------------------------------ Rosetta 2 (Apple Silicon)
#[cfg(target_os = "macos")]
fn apple_silicon() -> bool {
    Command::new("sysctl").args(["-n", "hw.optional.arm64"]).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "1").unwrap_or(false)
}
#[cfg(not(target_os = "macos"))]
fn apple_silicon() -> bool { false }

#[cfg(target_os = "macos")]
fn rosetta_ok() -> bool {
    Command::new("arch").args(["-x86_64", "/usr/bin/true"]).status().map(|s| s.success()).unwrap_or(false)
}

/// Sur Apple Silicon, vérifie Rosetta 2 et propose de l'installer (mot de passe macOS demandé par le système).
#[cfg(target_os = "macos")]
fn assurer_rosetta() -> Result<(), String> {
    if !apple_silicon() || rosetta_ok() { return Ok(()); }
    let rep = osa("display dialog \"Dofus Retro est une application Intel : macOS doit installer Rosetta 2 (gratuit, fourni par Apple). Installer maintenant ?\" with title \"Stratège Duo\" buttons {\"Annuler\",\"Installer Rosetta\"} default button \"Installer Rosetta\"");
    if rep.is_none() { return Err("Rosetta 2 est nécessaire pour lancer le jeu sur ce Mac.".into()); }
    let _ = osa("do shell script \"/usr/sbin/softwareupdate --install-rosetta --agree-to-license\" with administrator privileges");
    if rosetta_ok() { Ok(()) } else { Err("Rosetta 2 n'a pas pu être installé. Dans le Terminal : softwareupdate --install-rosetta --agree-to-license".into()) }
}
#[cfg(not(target_os = "macos"))]
fn assurer_rosetta() -> Result<(), String> { Ok(()) }

// ------------------------------------------------------------------ commandes
#[derive(Serialize)]
struct Etat {
    client_installe: bool,
    version_locale: Option<String>,
    version_cdn: Option<String>,
    coquille: Option<String>,
    compte: String,
}

#[tauri::command]
async fn etat() -> Result<Etat, String> {
    tauri::async_runtime::spawn_blocking(|| Etat {
        client_installe: exe_app().is_file() && retroclient_present(),
        version_locale: version_locale(),
        version_cdn: version_distante().ok(),
        coquille: trouver_coquille(),
        compte: fs::read_to_string(racine().join("compte.txt")).unwrap_or_default().trim().to_string(),
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn choisir_coquille() -> Option<String> {
    tauri::async_runtime::spawn_blocking(|| {
        osa("POSIX path of (choose file with prompt \"Choisis « Dofus Retro.app »\" of type {\"app\"})")
            .map(|s| s.trim_end_matches('/').to_string())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn installer(app: AppHandle, coquille: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !exe_app().is_file() {
            fs::create_dir_all(racine()).map_err(|e| e.to_string())?;
            match coquille.or_else(trouver_coquille) {
                // Dofus Retro officiel déjà présent sur le Mac : simple copie (rapide)
                Some(src) if Path::new(&src).join("Contents/MacOS/Dofus Retro").is_file() => {
                    emettre(&app, "Copie de la coquille Dofus Retro", -1.0);
                    copier_coquille(&src, &app_path())?;
                }
                Some(_) => return Err("Ce dossier n'est pas « Dofus Retro.app » (Contents/MacOS/Dofus Retro absent).".to_string()),
                // Sinon : téléchargement depuis le CDN public d'Ankama (Cytrus), comme Zaap
                None => { cytrus::installer_coquille(&app)?; }
            }
        }
        fs::create_dir_all(dossier_app()).map_err(|e| e.to_string())?;
        if !retroclient_present() { installer_retroclient(&app)?; }
        mettre_a_jour_interne(&app, true)?;
        emettre(&app, "Finalisation (signature locale)", -1.0);
        preparer_gatekeeper();
        emettre(&app, "Installation terminée", 100.0);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn mettre_a_jour(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || mettre_a_jour_interne(&app, false)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn mdp_memorise(login: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        let o = Command::new("security").args(["find-generic-password", "-s", "StrategeDuo", "-a", &login, "-w"]).output().ok()?;
        if o.status.success() { Some(String::from_utf8_lossy(&o.stdout).trim_end_matches('\n').to_string()) } else { None }
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn jouer(login: String, mdp: String, memoriser: bool, hote: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if login.trim().is_empty() || mdp.is_empty() { return Err("Compte et mot de passe requis.".to_string()); }
        if !exe_app().is_file() { return Err("Client non installé.".to_string()); }
        if memoriser {
            let _ = Command::new("security").args(["add-generic-password", "-U", "-s", "StrategeDuo", "-a", &login, "-w", &mdp]).status();
        }
        let _ = fs::create_dir_all(racine());
        let _ = fs::write(racine().join("compte.txt"), login.trim());
        preparer_flash();
        preparer_fenetre()?;
        demarrer_autologin(login.trim(), &mdp, hote.as_deref().unwrap_or(HOTE_JEU))?;
        // Journal du client (stdout/stderr d'Electron) : ~/Library/Logs/StrategeDuo-client.log, pour diagnostiquer un écran absent.
        let journal = home().join("Library/Logs/StrategeDuo-client.log");
        if let Some(p) = journal.parent() { let _ = fs::create_dir_all(p); }
        // Dofus Retro (Ankama) est un programme Intel (x86_64) : sur Mac Apple Silicon (M1/M2/M3) il tourne via Rosetta 2.
        assurer_rosetta()?;
        let mut cmd = if apple_silicon() {
            let mut c = Command::new("arch");
            c.arg("-x86_64").arg(exe_app());
            c
        } else {
            Command::new(exe_app())
        };
        cmd.env("ELECTRON_ENABLE_LOGGING", "1");
        if let Ok(f) = fs::OpenOptions::new().create(true).write(true).truncate(true).open(&journal) {
            if let Ok(f2) = f.try_clone() { cmd.stdout(f2); }
            cmd.stderr(f);
        }
        cmd.spawn().map_err(|e| format!("Lancement impossible : {e}"))?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn diagnostic(app: AppHandle) {
    eprintln!("DIAG apple_silicon={}", apple_silicon());
    let r = tauri::async_runtime::block_on(installer(app, None));
    eprintln!("DIAG installer: {r:?}");
    if r.is_ok() {
        // Faux compte et hôte local : le test ne contacte jamais le serveur de jeu avec des identifiants.
        let r = tauri::async_runtime::block_on(jouer("diagnostic".into(), "diagnostic".into(), false, Some("127.0.0.1".into())));
        eprintln!("DIAG jouer: {r:?}");
    }
    eprintln!("DIAG fin");
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            if diag() {
                let h = app.handle().clone();
                std::thread::spawn(move || diagnostic(h));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![etat, choisir_coquille, installer, mettre_a_jour, mdp_memorise, jouer])
        // Fermer la fenêtre la cache seulement : le launcher reste actif (autologin 8765) et se rouvre depuis le Dock.
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("erreur au démarrage de Stratège Duo")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            let _ = (&app, &event);
        });
}
