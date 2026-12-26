// What each project costs: the Claude Code conversations (~/.claude/projects/*/*.jsonl)
// summed by window title and by hour, then turned into points of the weekly limit.
//
// Nothing runs in the background: computed when asked. Each file is read once; next time
// only the lines added since are read (offset kept in ~/.cache/claude-usage/projets.json).
//
// A point is estimated: what the week has used so far (its %) divided by what the
// conversations cost at API prices since the reset. The week's ratio comes from
// historique.tsv once a whole week is in it, else from the current week.

use super::{estimation, load, local, save, ts, Paths};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

const SEMAINE: i64 = 7 * 86400;

// What comes from ~/perso is never read, listed nor quoted. Decided on folder names,
// before anything is opened. ~/perso, and where it really is if it is a link:
fn racines_perso() -> Vec<PathBuf> {
    let p = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("perso");
    let vrai = fs::canonicalize(&p).ok().filter(|v| *v != p);
    std::iter::once(p).chain(vrai).collect()
}

fn dossier_perso(p: &Path) -> bool {
    racines_perso().iter().any(|r| p.starts_with(r)) || p.components().any(|c| c.as_os_str().eq_ignore_ascii_case("perso"))
}

// Claude Code names the folder of a project after its path, every sign turned into « - »
fn projet_perso(nom: &str) -> bool {
    let code = |p: &PathBuf| p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
    nom.to_lowercase().contains("perso") || racines_perso().iter().map(code).any(|c| nom == c || nom.starts_with(&format!("{c}-")))
}

// a conversation started elsewhere, then moved to ~/perso
fn ligne_perso(l: &str, racines: &[String]) -> bool {
    racines.iter().any(|r| l.match_indices(r.as_str()).any(|(i, _)| matches!(l.as_bytes().get(i + r.len()), Some(b'"' | b'/'))))
}

// the working folder of a window: its Konsole, then the launcher, then Claude
fn fenetre_perso(pid: &str) -> bool {
    let mut rang = vec![pid.trim().to_string()];
    for _ in 0..4 {
        if rang.iter().any(|p| fs::read_link(format!("/proc/{p}/cwd")).is_ok_and(|d| dossier_perso(&d))) {
            return true;
        }
        let fils = rang.iter().flat_map(|p| fs::read_dir(format!("/proc/{p}/task")).into_iter().flatten().flatten());
        rang = fils.flat_map(|t| fs::read_to_string(t.path().join("children")).unwrap_or_default().split_whitespace().map(String::from).collect::<Vec<_>>()).collect();
    }
    false
}

// lu = read from cache, ecrit = sent fresh or written to cache, sortie = output, cout = $ at API prices
#[derive(Default, Clone, Copy)]
struct Tok {
    lu: f64,
    ecrit: f64,
    sortie: f64,
    cout: f64,
    n: f64,
}

impl Tok {
    fn add(&mut self, o: &Tok) {
        self.lu += o.lu;
        self.ecrit += o.ecrit;
        self.sortie += o.sortie;
        self.cout += o.cout;
        self.n += o.n;
    }
    fn json(&self) -> Value {
        json!([self.lu, self.ecrit, self.sortie, (self.cout * 1e4).round() / 1e4, self.n])
    }
    fn from(v: &Value) -> Tok {
        let f = |i: usize| v[i].as_f64().unwrap_or(0.0);
        Tok { lu: f(0), ecrit: f(1), sortie: f(2), cout: f(3), n: f(4) }
    }
}

// $ per million tokens: input, output, cache read (Anthropic's price list of 3/11/2026)
fn prix(model: &str) -> (f64, f64, f64) {
    match model {
        m if m.starts_with("claude-fable-5-2") || m.starts_with("claude-mythos-5-2") => (8.0, 40.0, 0.2),
        m if m.contains("fable") || m.contains("mythos") => (10.0, 50.0, 1.0),
        m if m.starts_with("claude-opus-5-5") || m.starts_with("claude-opus-5-6") => (4.0, 20.0, 0.2),
        m if m.contains("opus") => (5.0, 25.0, 0.5),
        m if m.starts_with("claude-sonnet-5") => (2.0, 10.0, 0.1),
        m if m.contains("sonnet") => (3.0, 15.0, 0.3),
        m if m.starts_with("claude-haiku-5") => (0.1, 0.5, 0.01),
        m if m.contains("haiku") => (1.0, 5.0, 0.1),
        _ => (4.0, 20.0, 0.2),
    }
}

fn tok(msg: &Value) -> Option<Tok> {
    let model = msg["model"].as_str()?;
    if model.starts_with('<') {
        return None;
    }
    let u = &msg["usage"];
    let g = |k: &str| u[k].as_f64().unwrap_or(0.0);
    let (pin, pout, plu) = prix(model);
    let fast = if u["speed"].as_str() == Some("fast") { 2.0 } else { 1.0 };
    let (c5, c1) = match u["cache_creation"].as_object() {
        Some(c) => (
            c.get("ephemeral_5m_input_tokens").and_then(Value::as_f64).unwrap_or(0.0),
            c.get("ephemeral_1h_input_tokens").and_then(Value::as_f64).unwrap_or(0.0),
        ),
        None => (g("cache_creation_input_tokens"), 0.0),
    };
    let (inp, lu, out) = (g("input_tokens"), g("cache_read_input_tokens"), g("output_tokens"));
    let cout = fast * (inp * pin + c5 * pin * 1.25 + c1 * pin * 2.0 + lu * plu + out * pout) / 1e6;
    Some(Tok { lu, ecrit: inp + c5 + c1, sortie: out, cout, n: 1.0 })
}

fn heure(t: i64) -> String {
    let tm = local(t);
    format!("{}-{:02}-{:02} {:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour)
}

fn debut(texte: &str) -> String {
    let t: String = texte.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(48).collect()
}

// a relay keeps its window's name: « Coordination 9 (28/11 12 h) » counts as « Coordination »
fn projet(titre: &str) -> String {
    let mut t = titre.trim();
    if let Some(i) = t.find(" (") {
        if t[i + 2..].starts_with(|c: char| c.is_ascii_digit()) {
            t = &t[..i];
        }
    }
    if let Some((a, b)) = t.rsplit_once(' ') {
        if !b.is_empty() && b.chars().all(|c| c.is_ascii_digit()) && b.len() <= 2 {
            t = a;
        }
    }
    t.to_string()
}

fn tete(line: &str) -> &str {
    let mut n = line.len().min(200);
    while !line.is_char_boundary(n) {
        n -= 1;
    }
    &line[..n]
}

fn prompt_texte(v: &Value) -> Option<&str> {
    if v["isMeta"].as_bool() == Some(true) {
        return None;
    }
    v["message"]["content"].as_str()
}

// Reads `f` from `e.off` on, adds what it finds to `e`. A line still being written is left for next time.
fn lire(f: &Path, e: &mut Map<String, Value>) {
    let Ok(mut file) = File::open(f) else { return };
    let off = e.get("off").and_then(Value::as_u64).unwrap_or(0);
    if file.seek(SeekFrom::Start(off)).is_err() {
        return;
    }
    let mut r = BufReader::with_capacity(1 << 20, file);
    let mut heures: BTreeMap<String, Tok> = BTreeMap::new();
    if let Some(Value::Object(h)) = e.get("h") {
        for (k, v) in h {
            heures.insert(k.clone(), Tok::from(v));
        }
    }
    let mut dernier = e.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let mut attente: Option<(String, Tok)> = None;
    let mut pos = off;
    let mut buf = Vec::new();
    let racines: Vec<String> = racines_perso().iter().map(|r| format!("\"cwd\":\"{}", r.display())).collect();
    loop {
        buf.clear();
        let Ok(n) = r.read_until(b'\n', &mut buf) else { break };
        if n == 0 || buf.last() != Some(&b'\n') {
            break;
        }
        pos += n as u64;
        let Ok(line) = std::str::from_utf8(&buf) else { continue };
        if ligne_perso(line, &racines) {
            e.clear();
            e.insert("prive".into(), json!(true));
            return;
        }
        let head = tete(line);
        if line.contains("\"type\":\"assistant\"") {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let id = v["message"]["id"].as_str().unwrap_or("").to_string();
            let Some(t) = v["timestamp"].as_str().and_then(ts) else { continue };
            let Some(k) = tok(&v["message"]) else { continue };
            if id == dernier {
                // the same answer written again, one line per block: keep the last numbers
                if let Some(a) = attente.as_mut() {
                    a.1 = k;
                }
                continue;
            }
            if let Some((h, k)) = attente.take() {
                heures.entry(h).or_default().add(&k);
            }
            dernier = id;
            attente = Some((heure(t), k));
        } else if head.contains("\"type\":\"custom-title\"") || head.contains("\"type\":\"agent-name\"") {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let t = v["customTitle"].as_str().or(v["agentName"].as_str()).unwrap_or("").trim();
            if !t.is_empty() && (head.contains("custom-title") || !e.contains_key("titre")) {
                e.insert("titre".into(), json!(t));
            }
        } else if !e.contains_key("debut") && head.contains("\"type\":\"user\"") {
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(p) = prompt_texte(&v) {
                e.insert("debut".into(), json!(debut(p)));
            }
        }
    }
    if let Some((h, k)) = attente {
        heures.entry(h).or_default().add(&k);
    }
    e.insert("off".into(), json!(pos));
    e.insert("id".into(), json!(dernier));
    e.insert("h".into(), Value::Object(heures.into_iter().map(|(k, v)| (k, v.json())).collect()));
}

fn fichiers(racine: &Path, depuis: i64) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut pile = vec![(racine.to_path_buf(), 0)];
    while let Some((d, prof)) = pile.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for x in rd.flatten() {
            let p = x.path();
            let Ok(m) = x.metadata() else { continue };
            if m.is_dir() {
                if prof < 3 && !(prof == 0 && projet_perso(&x.file_name().to_string_lossy())) {
                    pile.push((p, prof + 1));
                }
            } else if p.extension().is_some_and(|e| e == "jsonl") {
                let mt = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
                if mt.unwrap_or(0) >= depuis {
                    out.push((p, m.len()));
                }
            }
        }
    }
    out
}

fn cache_path() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    match std::env::var("XDG_CACHE_HOME") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home.join(".cache"),
    }
    .join("claude-usage/projets.json")
}

// session id of a file: its own name, or the folder above subagents/
fn session(f: &Path) -> String {
    let parent = f.parent();
    if parent.and_then(|p| p.file_name()).is_some_and(|n| n == "subagents") {
        if let Some(s) = parent.and_then(|p| p.parent()).and_then(|p| p.file_name()) {
            return s.to_string_lossy().into();
        }
    }
    f.file_stem().map(|s| s.to_string_lossy().into()).unwrap_or_default()
}

struct Donnees {
    // project -> hour -> tokens
    par: BTreeMap<String, BTreeMap<String, Tok>>,
    // project -> "r,g,b" of its window, kept after the window is closed
    rgb: Map<String, Value>,
}

// colors of the open windows (claude-couleurs/<couleur>.titre + claude-window/couleurs)
fn couleurs_ouvertes(rgb: &mut Map<String, Value>) {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let conf = match std::env::var("XDG_CONFIG_HOME") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => home.join(".config"),
    };
    let table: HashMap<String, String> = fs::read_to_string(conf.join("claude-window/couleurs"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut c = l.split_whitespace();
            Some((c.next()?.to_string(), c.next()?.to_string()))
        })
        .collect();
    let Ok(run) = std::env::var("XDG_RUNTIME_DIR") else { return };
    let Ok(rd) = fs::read_dir(PathBuf::from(run).join("claude-couleurs")) else { return };
    for x in rd.flatten() {
        let p = x.path();
        if p.extension().is_none_or(|e| e != "titre") {
            continue;
        }
        let c = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if fenetre_perso(&fs::read_to_string(p.with_extension("")).unwrap_or_default()) {
            continue;
        }
        let (Some(v), Ok(t)) = (table.get(&c), fs::read_to_string(&p)) else { continue };
        let t = projet(t.trim());
        if !t.is_empty() {
            rgb.insert(t, json!(v));
        }
    }
}

fn collecter(depuis: i64) -> Donnees {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let cp = cache_path();
    let mut cache = load(&cp);
    // cached dollars are computed on read: a new price table rereads everything (3: same prices, forgets ~/perso)
    let meme_prix = cache.insert("prix".into(), json!(3)) == Some(json!(3));
    let mut files = match cache.remove("f") {
        Some(Value::Object(m)) if meme_prix => m,
        _ => Map::new(),
    };
    let liste = fichiers(&home.join(".claude/projects"), depuis);
    for (p, taille) in &liste {
        let k = p.to_string_lossy().to_string();
        let e = files.entry(k).or_insert_with(|| json!({}));
        let Value::Object(e) = e else { continue };
        if e.contains_key("prive") {
            continue;
        }
        let vu = e.get("taille").and_then(Value::as_u64).unwrap_or(0);
        if *taille < vu {
            e.clear();
        }
        if *taille != vu {
            lire(p, e);
            e.insert("taille".into(), json!(taille));
        }
    }
    // files untouched for 5 weeks leave the cache
    let garde = depuis.min(super::now() as i64 - 5 * SEMAINE);
    let presents: std::collections::HashSet<String> = liste.iter().map(|(p, _)| p.to_string_lossy().to_string()).collect();
    files.retain(|k, _| {
        presents.contains(k)
            || fs::metadata(k)
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .is_some_and(|d| d.as_secs() as i64 >= garde)
    });

    let mut titres: HashMap<String, String> = HashMap::new();
    for (k, e) in &files {
        if let Some(t) = e["titre"].as_str() {
            titres.insert(session(Path::new(k)), t.to_string());
        }
    }
    let mut par: BTreeMap<String, BTreeMap<String, Tok>> = BTreeMap::new();
    for (k, e) in &files {
        if !presents.contains(k) {
            continue;
        }
        let p = Path::new(k);
        let sous = p.parent().and_then(|d| d.file_name()).is_some_and(|n| n == "subagents");
        let nom = match titres.get(&session(p)) {
            Some(t) => projet(t),
            None if sous => "(sous-agents sans titre)".into(),
            None => match e["debut"].as_str() {
                Some(d) if !d.is_empty() => format!("(sans titre) {d}"),
                _ => "(sans titre)".into(),
            },
        };
        let Some(h) = e["h"].as_object() else { continue };
        let dest = par.entry(nom).or_default();
        for (hk, v) in h {
            dest.entry(hk.clone()).or_default().add(&Tok::from(v));
        }
    }
    let mut rgb = match cache.remove("rgb") {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    };
    // a title without a conversation read here has no color to keep
    let connus: std::collections::HashSet<String> = titres.values().map(|t| projet(t)).collect();
    rgb.retain(|t, _| connus.contains(t));
    couleurs_ouvertes(&mut rgb);
    cache.insert("f".into(), Value::Object(files));
    cache.insert("rgb".into(), Value::Object(rgb.clone()));
    let _ = save(&cp, &Value::Object(cache));
    Donnees { par, rgb }
}

fn h_of(t: i64) -> String {
    heure(t)
}

struct Sem {
    debut: i64,
    fin: i64,
    u: f64,
}

// Weeks to the hour, from historique.tsv plus the current numbers. A week that was reset early
// makes two: up to the early reset, and from there.
fn semaines(p: &Paths, u_now: f64, r_now: i64) -> Vec<Sem> {
    let h = |t: i64| (t + 1800) / 3600 * 3600;
    let ps = estimation::semaines(&p.sdir.join("historique.tsv"));
    let mut out: Vec<Sem> = Vec::new();
    for q in &ps {
        if let Some(d) = out.last_mut() {
            d.fin = d.fin.min(h(q.debut));
        }
        out.push(Sem { debut: h(q.debut), fin: h(q.r), u: q.haut() });
    }
    let now = super::now() as i64;
    match (out.last_mut(), ps.last()) {
        (Some(d), Some(q)) if d.fin == h(r_now) => {
            if !estimation::perime(d.u, u_now, (now - q.fin) as f64) {
                d.u = d.u.max(u_now);
            }
        }
        _ if r_now > 0 => out.push(Sem { debut: h(r_now) - SEMAINE, fin: h(r_now), u: u_now }),
        _ => {}
    }
    out
}

pub fn projets(p: &Paths, st: &Map<String, Value>, args: &[String]) {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let en_json = args.iter().any(|a| a == "--json");
    let jours: i64 = get("--jours").and_then(|s| s.parse().ok()).unwrap_or(7).clamp(1, 35);
    let now = super::now() as i64;
    let w = st.get("last").and_then(|l| l.get("seven_day")).cloned().unwrap_or(Value::Null);
    let (u7, r7) = (w["u"].as_f64().unwrap_or(0.0), w["r"].as_i64().unwrap_or(0));
    let sem = semaines(p, u7, r7);
    let debut_semaine = if r7 > 0 { sem.last().map_or(r7 - SEMAINE, |s| s.debut) } else { now - SEMAINE };
    let tm = local(now);
    let minuit = now - (tm.tm_hour as i64 * 3600 + tm.tm_min as i64 * 60 + tm.tm_sec as i64);
    let depuis_jours = minuit - (jours - 1) * 86400;
    let depuis = depuis_jours.min(debut_semaine) - 3600;
    let d = collecter(depuis);

    // $ per point, week by week; a week without its own measure takes the current one
    let cout_entre = |a: i64, b: i64| -> f64 {
        let (ha, hb) = (h_of(a), h_of(b));
        d.par.values().flat_map(|h| h.range(ha.clone()..hb.clone())).map(|(_, t)| t.cout).sum()
    };
    let mut taux: Vec<(String, String, f64)> = Vec::new(); // (from, to, $ per point)
    for s in &sem {
        let c = cout_entre(s.debut, s.fin);
        if s.u >= 1.0 && c > 0.0 {
            taux.push((h_of(s.debut), h_of(s.fin), c / s.u));
        }
    }
    let mesure = taux.last().map(|x| x.2);
    let par_point = |hk: &str| -> Option<f64> {
        taux.iter().find(|(a, b, _)| hk >= a.as_str() && hk < b.as_str()).map(|x| x.2).or(mesure)
    };

    let h_sem = h_of(debut_semaine);
    let h_jours = h_of(depuis_jours);
    struct Ligne {
        nom: String,
        semaine: Tok,
        points: f64,
        jours: BTreeMap<String, f64>,
    }
    let mut lignes: Vec<Ligne> = Vec::new();
    let mut tot_jours: BTreeMap<String, f64> = BTreeMap::new();
    let mut tot = Tok::default();
    let mut tot_points = 0.0;
    for (nom, h) in &d.par {
        let mut l = Ligne { nom: nom.clone(), semaine: Tok::default(), points: 0.0, jours: BTreeMap::new() };
        for (hk, t) in h {
            let pts = par_point(hk).map(|pp| t.cout / pp).unwrap_or(0.0);
            if hk.as_str() >= h_sem.as_str() {
                l.semaine.add(t);
                l.points += pts;
            }
            if hk.as_str() >= h_jours.as_str() {
                let j = hk[..10].to_string();
                *l.jours.entry(j.clone()).or_default() += pts;
                *tot_jours.entry(j).or_default() += pts;
            }
        }
        if l.semaine.n > 0.0 || !l.jours.is_empty() {
            tot.add(&l.semaine);
            tot_points += l.points;
            lignes.push(l);
        }
    }
    lignes.sort_by(|a, b| b.points.total_cmp(&a.points).then(b.jours.values().sum::<f64>().total_cmp(&a.jours.values().sum::<f64>())));

    if en_json {
        let out = json!({
            "t": now,
            "semaine": {"u": u7, "debut": debut_semaine, "fin": r7, "dollars_par_point": mesure.map(|x| (x * 1000.0).round() / 1000.0), "points": (tot_points * 10.0).round() / 10.0, "tok": tot.json()},
            "projets": lignes.iter().map(|l| json!({
                "titre": l.nom,
                "rgb": d.rgb.get(&l.nom).cloned().unwrap_or(Value::Null),
                "points": (l.points * 100.0).round() / 100.0,
                "tok": l.semaine.json(),
                "jours": l.jours.iter().map(|(k, v)| (k.clone(), json!((v * 100.0).round() / 100.0))).collect::<Map<String, Value>>(),
            })).collect::<Vec<_>>(),
            "jours": tot_jours.iter().map(|(k, v)| (k.clone(), json!((v * 10.0).round() / 10.0))).collect::<Map<String, Value>>(),
        });
        println!("{out}");
        return;
    }
    let m = |x: f64| if x >= 1e6 { format!("{:.1} M", x / 1e6) } else { format!("{:.0} k", x / 1e3) };
    let dt = local(debut_semaine);
    println!(
        "Semaine depuis le {}/{} à {} h : {:.0} % utilisés{}",
        dt.tm_mday,
        dt.tm_mon + 1,
        dt.tm_hour,
        u7,
        match mesure {
            Some(x) => format!(", 1 point ≈ {x:.2} $ au prix de l'API"),
            None => " (pas encore de mesure : points inconnus)".into(),
        }
    );
    println!("\n{:<38} {:>6} {:>5} {:>9} {:>9} {:>8} {:>5}", "Projet (titre de la fenêtre)", "points", "part", "lus", "écrits", "sortie", "msg");
    for l in lignes.iter().filter(|l| l.semaine.n > 0.0) {
        let nom: String = l.nom.chars().take(38).collect();
        let part = if tot.cout > 0.0 { 100.0 * l.semaine.cout / tot.cout } else { 0.0 };
        println!(
            "{:<38} {:>6.1} {:>4.0}% {:>9} {:>9} {:>8} {:>5}",
            nom, l.points, part, m(l.semaine.lu), m(l.semaine.ecrit), m(l.semaine.sortie), l.semaine.n
        );
    }
    println!("{:<38} {:>6.1} {:>5} {:>9} {:>9} {:>8} {:>5}", "Total", tot_points, "", m(tot.lu), m(tot.ecrit), m(tot.sortie), tot.n);
    println!("\nPar jour (points de la semaine, ≈) :");
    for (j, v) in tot_jours.iter().rev() {
        let mut top: Vec<(&str, f64)> = lignes.iter().filter_map(|l| l.jours.get(j).map(|x| (l.nom.as_str(), *x))).collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1));
        let t: Vec<String> = top.iter().take(3).map(|(n, x)| format!("{} {:.1}", n.chars().take(24).collect::<String>(), x)).collect();
        println!("  {}  {:>5.1}   {}", &j[5..], v, t.join(" · "));
    }
}

// --tours TITRE : each of his messages in the windows with that title, and what it cost,
// to measure a « point » before and after a change. Reads those files in full.
pub fn tours(p: &Paths, st: &Map<String, Value>, titre: &str, jours: i64) {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let now = super::now() as i64;
    let liste = fichiers(&home.join(".claude/projects"), now - jours * 86400);
    let cache = load(&cache_path());
    let w = st.get("last").and_then(|l| l.get("seven_day")).cloned().unwrap_or(Value::Null);
    let (u7, r7) = (w["u"].as_f64().unwrap_or(0.0), w["r"].as_i64().unwrap_or(0));
    let sem = semaines(p, u7, r7);
    let mut sessions: Vec<PathBuf> = Vec::new();
    let t_low = titre.to_lowercase();
    for (f, _) in &liste {
        let k = f.to_string_lossy();
        let t = cache["f"][k.as_ref()]["titre"].as_str().unwrap_or("");
        if projet(t).to_lowercase() == t_low {
            sessions.push(f.clone());
        }
    }
    let mut tours: Vec<(i64, String, Tok, String)> = Vec::new();
    for f in &sessions {
        let s = session(f);
        let Ok(file) = File::open(f) else { continue };
        let mut cur: Option<(i64, String, Tok)> = None;
        let mut dernier = String::new();
        let mut prec = Tok::default();
        for line in BufReader::new(file).lines().map_while(Result::ok) {
            let head = tete(&line);
            if head.contains("\"type\":\"user\"") {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let Some(texte) = v["message"]["content"].as_str() else { continue };
                let Some(t) = v["timestamp"].as_str().and_then(ts) else { continue };
                if let Some(c) = cur.take() {
                    tours.push((c.0, c.1, c.2, s.clone()));
                }
                cur = Some((t, debut(texte), Tok::default()));
                dernier.clear();
            } else if line.contains("\"type\":\"assistant\"") {
                let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                let Some(k) = tok(&v["message"]) else { continue };
                let id = v["message"]["id"].as_str().unwrap_or("").to_string();
                let Some(c) = cur.as_mut() else { continue };
                if id == dernier {
                    c.2.lu -= prec.lu;
                    c.2.ecrit -= prec.ecrit;
                    c.2.sortie -= prec.sortie;
                    c.2.cout -= prec.cout;
                    c.2.n -= 1.0;
                }
                c.2.add(&k);
                prec = k;
                dernier = id;
            }
        }
        if let Some(c) = cur.take() {
            tours.push((c.0, c.1, c.2, s.clone()));
        }
    }
    tours.retain(|x| x.0 >= now - jours * 86400);
    tours.sort_by_key(|x| x.0);
    let par_point = sem_ratio(&sem);
    println!("{:<12} {:>7} {:>6} {:>8} {:>8} {:>4}  {}", "quand", "points", "$", "lus", "écrits", "appels", "message");
    for (t, d, k, _) in &tours {
        let tm = local(*t);
        let pts = par_point.map(|pp| format!("{:.2}", k.cout / pp)).unwrap_or("?".into());
        println!(
            "{:02}/{:02} {:02}:{:02}  {:>7} {:>6.2} {:>7.0}k {:>7.0}k {:>4}  {}",
            tm.tm_mday, tm.tm_mon + 1, tm.tm_hour, tm.tm_min, pts, k.cout, k.lu / 1e3, k.ecrit / 1e3, k.n, d
        );
    }
}

fn sem_ratio(sem: &[Sem]) -> Option<f64> {
    let s = sem.last()?;
    let c: f64 = collecter_cout(s.debut);
    (s.u >= 1.0 && c > 0.0).then(|| c / s.u)
}

fn collecter_cout(depuis: i64) -> f64 {
    let d = collecter(depuis);
    let h = h_of(depuis);
    d.par.values().flat_map(|x| x.range(h.clone()..)).map(|(_, t)| t.cout).sum()
}
