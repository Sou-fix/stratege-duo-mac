// Téléchargement de « Dofus Retro.app » (macOS) depuis le CDN public d'Ankama (Cytrus), comme le fait Zaap.
// Principe (vu dans cytrus-v6) :
//   cytrus.json -> version ; <jeu>/releases/<release>/<plateforme>/<version>.manifest (FlatBuffers)
//   -> fragments (« darwin » = la coquille Electron + PepperFlash) -> fichiers découpés en chunks (sha1)
//   -> chunks rangés dans des bundles : <jeu>/bundles/<2 car.>/<hash>.
// Aucun logiciel d'Ankama n'est hébergé chez nous : tout vient de cytrus.cdn.ankama.com.
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use sha1::{Digest, Sha1};
use tauri::AppHandle;

use super::{client_http, emettre, racine, telecharger};

const CYTRUS: &str = "https://cytrus.cdn.ankama.com";
const JEU: &str = "retro";
const PLATEFORME: &str = "darwin";
const RELEASE: &str = "main";
const FRAGMENT: &str = "darwin";
/// Le retroclient de la coquille officielle est remplacé par le nôtre (dofus1.50.zip + updates.zip) : inutile de le télécharger.
const IGNORER: &str = "Dofus Retro.app/Contents/Resources/app/retroclient/";

// ------------------------------------------------------------------ lecteur FlatBuffers minimal
#[derive(Clone, Copy)]
struct Table<'a> {
    b: &'a [u8],
    p: usize,
    vt: usize,
    vl: usize,
}

fn lire_u32(b: &[u8], pos: usize) -> Result<usize, String> {
    let s = b.get(pos..pos + 4).ok_or("manifeste tronqué")?;
    Ok(u32::from_le_bytes(s.try_into().unwrap()) as usize)
}

impl<'a> Table<'a> {
    fn new(b: &'a [u8], p: usize) -> Result<Self, String> {
        let so = i32::from_le_bytes(b.get(p..p + 4).ok_or("manifeste tronqué")?.try_into().unwrap());
        let vt = (p as i64 - so as i64) as usize;
        let vl = u16::from_le_bytes(b.get(vt..vt + 2).ok_or("manifeste invalide")?.try_into().unwrap()) as usize;
        Ok(Table { b, p, vt, vl })
    }
    fn racine(b: &'a [u8]) -> Result<Self, String> {
        Table::new(b, lire_u32(b, 0)?)
    }
    fn off(&self, o: usize) -> usize {
        if o + 2 <= self.vl {
            u16::from_le_bytes(self.b[self.vt + o..self.vt + o + 2].try_into().unwrap()) as usize
        } else {
            0
        }
    }
    fn i64(&self, o: usize) -> i64 {
        let f = self.off(o);
        if f == 0 { return 0; }
        self.b.get(self.p + f..self.p + f + 8).map(|s| i64::from_le_bytes(s.try_into().unwrap())).unwrap_or(0)
    }
    fn u8(&self, o: usize) -> u8 {
        let f = self.off(o);
        if f == 0 { 0 } else { self.b.get(self.p + f).copied().unwrap_or(0) }
    }
    /// Début (après la longueur) et longueur d'un vecteur/chaîne
    fn vecteur(&self, o: usize) -> Result<Option<(usize, usize)>, String> {
        let f = self.off(o);
        if f == 0 { return Ok(None); }
        let q = self.p + f;
        let q = q + lire_u32(self.b, q)?;
        Ok(Some((q + 4, lire_u32(self.b, q)?)))
    }
    fn chaine(&self, o: usize) -> Result<Option<String>, String> {
        Ok(match self.vecteur(o)? {
            Some((d, n)) => Some(String::from_utf8_lossy(self.b.get(d..d + n).ok_or("manifeste tronqué")?).into_owned()),
            None => None,
        })
    }
    fn octets(&self, o: usize) -> Result<&'a [u8], String> {
        Ok(match self.vecteur(o)? {
            Some((d, n)) => self.b.get(d..d + n).ok_or("manifeste tronqué")?,
            None => &[],
        })
    }
    fn tables(&self, o: usize) -> Result<Vec<Table<'a>>, String> {
        let mut v = Vec::new();
        if let Some((d, n)) = self.vecteur(o)? {
            for i in 0..n {
                let e = d + i * 4;
                v.push(Table::new(self.b, e + lire_u32(self.b, e)?)?);
            }
        }
        Ok(v)
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}

// ------------------------------------------------------------------ modèle
struct Fichier {
    nom: String,
    taille: i64,
    hash: Vec<u8>,
    chunks: Vec<String>, // hashes hex ; vide => le fichier entier est un chunk (hash du fichier)
    exec: bool,
    lien: Option<String>,
}

struct Emplacement {
    bundle: usize,
    offset: u64,
    taille: u64,
}

pub fn version_retro() -> Result<String, String> {
    let c = client_http()?;
    let j: serde_json::Value = c.get(format!("{CYTRUS}/cytrus.json")).send().and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())
        .and_then(|r| r.text().map_err(|e| e.to_string()))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))?;
    j["games"][JEU]["platforms"][PLATEFORME][RELEASE].as_str().map(|s| s.to_string())
        .ok_or_else(|| "version Retro/darwin introuvable dans cytrus.json".to_string())
}

/// Télécharge « Dofus Retro.app » (fragment darwin) dans `racine()`. Renvoie le dossier de l'app.
pub fn installer_coquille(app: &AppHandle) -> Result<PathBuf, String> {
    emettre(app, "Recherche de la version Dofus Retro (Ankama)", -1.0);
    let version = version_retro()?;
    let tmp = racine().join("tmp");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;

    // 1. manifeste
    let mf = tmp.join("retro.manifest");
    telecharger(app, &format!("{CYTRUS}/{JEU}/releases/{RELEASE}/{PLATEFORME}/{version}.manifest"), &mf, "Lecture du manifeste Ankama")?;
    let donnees = fs::read(&mf).map_err(|e| e.to_string())?;
    let racine_t = Table::racine(&donnees)?;
    let fragment = racine_t.tables(4)?.into_iter()
        .find(|f| f.chaine(4).ok().flatten().as_deref() == Some(FRAGMENT))
        .ok_or("fragment « darwin » absent du manifeste")?;

    // 2. fichiers à installer
    let mut fichiers = Vec::new();
    for f in fragment.tables(6)? {
        let nom = f.chaine(4)?.unwrap_or_default();
        if nom.starts_with(IGNORER) || nom.contains("..") || nom.starts_with('/') { continue; }
        let mut chunks = Vec::new();
        for c in f.tables(10)? { chunks.push(hex(c.octets(4)?)); }
        fichiers.push(Fichier {
            nom, taille: f.i64(6), hash: f.octets(8)?.to_vec(), chunks,
            exec: f.u8(12) != 0, lien: f.chaine(14)?,
        });
    }

    // 3. index des chunks -> bundle
    let mut bundles: Vec<String> = Vec::new();
    let mut index: HashMap<String, Emplacement> = HashMap::new();
    for b in fragment.tables(8)? {
        let bi = bundles.len();
        bundles.push(hex(b.octets(4)?));
        for c in b.tables(6)? {
            index.insert(hex(c.octets(4)?), Emplacement { bundle: bi, offset: c.i64(8) as u64, taille: c.i64(6) as u64 });
        }
    }
    let mut utiles: HashSet<usize> = HashSet::new();
    for f in &fichiers {
        if f.lien.is_some() || f.taille == 0 { continue; }
        let cles: Vec<String> = if f.chunks.is_empty() { vec![hex(&f.hash)] } else { f.chunks.clone() };
        for k in cles {
            utiles.insert(index.get(&k).ok_or_else(|| format!("chunk introuvable pour {}", f.nom))?.bundle);
        }
    }

    // 4. bundles utiles
    let mut ordre: Vec<usize> = utiles.into_iter().collect();
    ordre.sort();
    let total = ordre.len();
    for (n, bi) in ordre.iter().enumerate() {
        let h = &bundles[*bi];
        let dest = tmp.join(h);
        let etape = format!("Téléchargement de Dofus Retro ({}/{})", n + 1, total);
        telecharger(app, &format!("{CYTRUS}/{JEU}/bundles/{}/{}", &h[..2], h), &dest, &etape)?;
    }

    // 5. assemblage
    emettre(app, "Assemblage de Dofus Retro", -1.0);
    let cible = racine();
    let mut ouverts: HashMap<usize, fs::File> = HashMap::new();
    let nb = fichiers.len().max(1);
    for (i, f) in fichiers.iter().enumerate() {
        let chemin = cible.join(&f.nom);
        if let Some(p) = chemin.parent() { fs::create_dir_all(p).map_err(|e| e.to_string())?; }
        if let Some(lien) = &f.lien {
            let _ = fs::remove_file(&chemin);
            creer_lien(lien, &chemin)?;
            continue;
        }
        let mut out = fs::File::create(&chemin).map_err(|e| format!("{}: {e}", f.nom))?;
        if f.taille > 0 {
            let cles: Vec<String> = if f.chunks.is_empty() { vec![hex(&f.hash)] } else { f.chunks.clone() };
            let mut sha = Sha1::new();
            for k in &cles {
                let e = &index[k];
                if !ouverts.contains_key(&e.bundle) {
                    ouverts.insert(e.bundle, fs::File::open(tmp.join(&bundles[e.bundle])).map_err(|e| e.to_string())?);
                }
                let bf = ouverts.get_mut(&e.bundle).unwrap();
                bf.seek(SeekFrom::Start(e.offset)).map_err(|e| e.to_string())?;
                let mut buf = vec![0u8; e.taille as usize];
                bf.read_exact(&mut buf).map_err(|e| e.to_string())?;
                sha.update(&buf);
                out.write_all(&buf).map_err(|e| e.to_string())?;
            }
            if f.hash.len() == 20 && sha.finalize().as_slice() != f.hash.as_slice() {
                return Err(format!("empreinte invalide : {}", f.nom));
            }
        }
        drop(out);
        definir_droits(&chemin, f.exec);
        if i % 200 == 0 { emettre(app, "Assemblage de Dofus Retro", i as f64 * 100.0 / nb as f64); }
    }
    drop(ouverts);
    let _ = fs::remove_dir_all(&tmp);
    emettre(app, "Dofus Retro téléchargé", 100.0);
    Ok(cible.join("Dofus Retro.app"))
}

#[cfg(unix)]
fn definir_droits(p: &Path, exec: bool) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(p, fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }));
}
#[cfg(not(unix))]
fn definir_droits(_p: &Path, _exec: bool) {}

#[cfg(unix)]
fn creer_lien(cible: &str, chemin: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(cible, chemin).map_err(|e| e.to_string())
}
#[cfg(not(unix))]
fn creer_lien(_cible: &str, _chemin: &Path) -> Result<(), String> {
    Err("liens symboliques : réservé à macOS".into())
}
