// When the two limits will be full at the current pace, from historique.tsv only.
// Methods picked by replaying a month of history:
//   5 h  : half the pace of the last 30 min, half the pace since the window opened
//   week : half the pace of the last 48 h (previous week included, minus the time it was
//          full), half the pace since the week began
use std::fs;
use std::path::Path;

use serde_json::{json, Value};

use crate::{hm, local};

const CINQ_H: i64 = 5 * 3600;
const SEMAINE: i64 = 7 * 86400;

#[derive(Clone, Copy)]
pub struct Point {
    pub t: i64,
    pub u5: f64,
    pub r5: i64,
    pub u7: f64,
    pub r7: i64,
}

pub struct Periode {
    pub debut: i64,
    pub r: i64,
    pub fin: i64,
    pts: Vec<(i64, f64)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Est {
    Pleine(i64),
    Atteinte(i64),
    Pas(i64),
    Recul,
    Bloquee,
}

// The week can be reset early and keep its reset time: idle windows then go on
// announcing the old number. The week never gains 10 points at once, plus 15 an hour.
pub fn perime(avant: f64, apres: f64, secs: f64) -> bool {
    apres - avant > 10.0 + 15.0 * secs.max(0.0) / 3600.0
}

pub fn lire(f: &Path) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::new();
    let mut chute = 0;
    for l in fs::read_to_string(f).unwrap_or_default().lines() {
        let c: Vec<f64> = l.split('\t').filter_map(|x| x.parse().ok()).collect();
        let [t, u5, r5, u7, r7] = c[..] else { continue };
        let p = Point { t: t as i64, u5, r5: r5 as i64, u7, r7: r7 as i64 };
        if p.r7 == 0 || p.r7 - p.t > SEMAINE + 3600 {
            continue;
        }
        if let Some(d) = out.last().filter(|d| d.r7 == p.r7) {
            if p.u7 < d.u7 - 3.0 {
                chute = p.r7;
            } else if chute == p.r7 && perime(d.u7, p.u7, (p.t - d.t) as f64) {
                continue;
            }
        }
        out.push(p);
    }
    out
}

fn periodes(pts: &[Point], long: i64) -> Vec<Periode> {
    let mut ps: Vec<Periode> = Vec::new();
    for p in pts {
        let (u, r) = if long == CINQ_H { (p.u5, p.r5) } else { (p.u7, p.r7) };
        if r == 0 {
            continue;
        }
        let mut debut = r - long;
        if let Some(d) = ps.last_mut().filter(|d| (d.r - r).abs() <= 120) {
            let haut = d.pts[d.pts.len() - 1].1;
            if u >= haut - 3.0 {
                if u > haut {
                    d.pts.push((p.t, u));
                }
                d.fin = p.t;
                continue;
            }
            // the week starts again with the 5 h opened after its last move
            debut = if long == SEMAINE && p.r5 > 0 { (p.r5 - CINQ_H).clamp(d.pts[d.pts.len() - 1].0, p.t) } else { d.fin };
        }
        ps.push(Periode { debut, r, fin: p.t, pts: vec![(p.t, u)] });
    }
    ps
}

// The weeks of the history; one that was reset early counts as two.
pub fn semaines(f: &Path) -> Vec<Periode> {
    periodes(&lire(f), SEMAINE)
}

impl Periode {
    pub fn haut(&self) -> f64 {
        self.pts[self.pts.len() - 1].1
    }

    // A gap of more than an hour is a PC asleep: the number stays put, then jumps.
    fn val(&self, t: i64) -> f64 {
        let (mut a, mut x) = (self.debut, 0.0);
        for &(b, y) in &self.pts {
            if t < b {
                let part = if b - a > 3600 { 0.0 } else { (t - a).max(0) as f64 / (b - a).max(1) as f64 };
                return x + (y - x) * part;
            }
            (a, x) = (b, y);
        }
        x
    }

    fn pleine(&self) -> Option<i64> {
        self.pts.iter().find(|p| p.1 >= 100.0).map(|p| p.0)
    }

    fn depuis_debut(&self, t: i64, u: f64) -> f64 {
        u / (t - self.debut).max(1) as f64
    }
}

fn atteinte(u: f64, t: i64, r: i64, pace: f64) -> Est {
    let reste = (100.0 - u) / pace;
    if pace > 0.0 && reste < (r - t) as f64 {
        Est::Atteinte(t + reste as i64)
    } else {
        Est::Pas(r)
    }
}

fn cinq_heures(pts: &[Point], t: i64, u: f64, r: i64) -> Est {
    if u >= 100.0 {
        return Est::Pleine(r);
    }
    let ps = periodes(pts, CINQ_H);
    let Some(p) = ps.last().filter(|p| (p.r - r).abs() <= 120 && u >= 5.0 && t - p.debut >= 1200) else {
        return Est::Recul;
    };
    let a = p.debut.max(t - 1800);
    let vif = (u - p.val(a)) / (t - a) as f64;
    atteinte(u, t, r, (vif + p.depuis_debut(t, u)) / 2.0)
}

fn semaine(pts: &[Point], t: i64, u: f64, r: i64) -> Est {
    if u >= 100.0 {
        return Est::Pleine(r);
    }
    let ps = periodes(pts, SEMAINE);
    let Some(p) = ps.last().filter(|p| (p.r - r).abs() <= 120 && u >= 2.0 && t - p.debut >= 3 * 3600) else {
        return Est::Recul;
    };
    let (mut reste, mut points, mut duree) = (48 * 3600, 0.0, 0);
    let mut suivante = t;
    for q in ps.iter().rev() {
        let c = suivante.min(q.r).min(q.pleine().unwrap_or(i64::MAX));
        let b = q.debut.max(c - reste);
        suivante = q.debut;
        if c > b {
            points += q.val(c) - q.val(b);
            duree += c - b;
            reste -= c - b;
        }
        if reste <= 0 {
            break;
        }
    }
    atteinte(u, t, r, (points / duree.max(1) as f64 + p.depuis_debut(t, u)) / 2.0)
}

pub fn estimer(pts: &[Point], t: i64, (u5, r5): (f64, i64), (u7, r7): (f64, i64)) -> (Est, Est) {
    let sem = semaine(pts, t, u7, r7);
    let cinq = match sem {
        Est::Pleine(_) if u5 < 100.0 => Est::Bloquee,
        _ => cinq_heures(pts, t, u5, r5),
    };
    (cinq, sem)
}

const JOURS: [&str; 7] = ["dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi"];

fn heure(t: i64) -> String {
    let tm = local(t);
    match tm.tm_min {
        0 => format!("{} h", tm.tm_hour),
        m => format!("{} h {m:02}", tm.tm_hour),
    }
}

// The typical error is 40 min on the 5 h and 7 h on the week: no more detail than that.
fn vers(x: i64, t: i64) -> String {
    let pas = if x - t > 3600 { 1800 } else { 900 };
    format!("vers {}", heure(((x + pas / 2) / pas * pas).max(t)))
}

fn moment(x: i64, t: i64) -> String {
    let tm = local(x);
    let jour = tm.tm_wday as usize;
    if x - t > 48 * 3600 {
        return format!("plutôt {}", JOURS[jour]);
    }
    // 0 h to 6 h belong to the evening before
    let auj = local(t).tm_yday == tm.tm_yday;
    if x - t < 24 * 3600 && local(t - 6 * 3600).tm_yday == local(x - 6 * 3600).tm_yday && (tm.tm_hour < 6 || tm.tm_hour == 23) {
        return "cette nuit".into();
    }
    if auj && tm.tm_hour >= 6 {
        return ["ce matin", "cet après-midi", "ce soir"][(tm.tm_hour as usize / 6 - 1).min(2)].into();
    }
    let nuit = |soir: usize| format!("dans la nuit de {} à {}", JOURS[soir], JOURS[(soir + 1) % 7]);
    match tm.tm_hour {
        0..=5 => nuit((jour + 6) % 7),
        6..=11 => format!("{} matin", JOURS[jour]),
        12..=17 => format!("{} après-midi", JOURS[jour]),
        18..=22 => format!("{} soir", JOURS[jour]),
        _ => nuit(jour),
    }
}

fn remise(r: i64, sem: bool) -> String {
    if sem {
        format!("{} à {}", JOURS[local(r).tm_wday as usize], heure(r))
    } else {
        format!("à {}", heure(r))
    }
}

pub fn court(e: Est, t: i64, sem: bool) -> String {
    match e {
        Est::Pleine(_) => "pleine".into(),
        Est::Atteinte(x) if sem => moment(x, t),
        Est::Atteinte(x) => vers(x, t),
        Est::Pas(_) => "pas avant la remise à zéro".into(),
        Est::Recul => "pas encore assez de recul".into(),
        Est::Bloquee => "bloquée par la semaine".into(),
    }
}

fn phrase(e: Est, t: i64, sem: bool) -> String {
    let nom = if sem { "Semaine" } else { "5 h" };
    match e {
        Est::Pleine(r) => format!("{nom} : déjà pleine, remise à zéro {}.", remise(r, sem)),
        Est::Atteinte(_) => format!("{nom} : à ce rythme, pleine {}.", court(e, t, sem)),
        Est::Pas(r) => format!("{nom} : à ce rythme, pas pleine avant la remise à zéro, {}.", remise(r, sem)),
        _ => format!("{nom} : {}.", court(e, t, sem)),
    }
}

pub fn texte((cinq, sem): (Est, Est), t: i64) -> String {
    format!("{}\n{}", phrase(cinq, t, false), phrase(sem, t, true))
}

pub fn json(est: (Est, Est), t: i64) -> Value {
    let un = |e: Est, sem: bool| {
        let (k, x) = match e {
            Est::Pleine(r) => ("pleine", r),
            Est::Atteinte(x) => ("atteinte", x),
            Est::Pas(r) => ("pas", r),
            Est::Recul => ("recul", 0),
            Est::Bloquee => ("bloquee", 0),
        };
        json!({"k": k, "t": x, "x": court(e, t, sem)})
    };
    json!({"s": un(est.0, false), "w": un(est.1, true)})
}

// One line every 10 min of the history, each estimate made with what was known then:
// time, 5 h (state, when), week (state, when). To score a method.
pub fn rejeu(f: &Path) {
    let pts = lire(f);
    let (Some(a), Some(z)) = (pts.first(), pts.last()) else { return };
    let mut t = a.t;
    while t < z.t {
        let n = pts.partition_point(|p| p.t <= t);
        let vus = &pts[..n];
        let d = vus[n - 1];
        let (u5, r5) = if d.r5 > t { (d.u5, d.r5) } else { (0.0, 0) };
        let (u7, r7) = if d.r7 > t { (d.u7, d.r7) } else { (0.0, 0) };
        let v = json(estimer(vus, t, (u5, r5), (u7, r7)), t);
        let s = |k: &str| format!("{}\t{}", v[k]["k"].as_str().unwrap_or(""), v[k]["t"]);
        println!("{t}\t{}\t{}\t{} {}", s("s"), s("w"), hm(t), v["w"]["x"]);
        t += 600;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R7: i64 = 1_798_556_400; // mar. 29/12/2026 16:00

    fn suite(de: (i64, f64, f64), a: (i64, f64, f64), r5: i64) -> Vec<Point> {
        (0..=20)
            .map(|i| {
                let f = i as f64 / 20.0;
                let mix = |x: f64, y: f64| (x + (y - x) * f).round();
                Point { t: de.0 + ((a.0 - de.0) as f64 * f) as i64, u5: mix(de.1, a.1), r5, u7: mix(de.2, a.2), r7: R7 }
            })
            .collect()
    }

    #[test]
    fn les_cinq_heures() {
        let r = R7 - 4 * 86400;
        let d = r - CINQ_H;
        // 25 % an hour since the start: full after 4 h
        let pts = suite((d, 0.0, 10.0), (d + 7200, 50.0, 17.0), r);
        let Est::Atteinte(x) = cinq_heures(&pts, d + 7200, 50.0, r) else { panic!() };
        assert!((x - (d + 4 * 3600)).abs() < 600, "{}", x - d);
        // 10 % an hour: not before the reset
        let pts = suite((d, 0.0, 10.0), (d + 7200, 20.0, 13.0), r);
        assert_eq!(cinq_heures(&pts, d + 7200, 20.0, r), Est::Pas(r));
        assert_eq!(cinq_heures(&pts, d + 600, 20.0, r), Est::Recul);
        assert_eq!(cinq_heures(&pts, d + 7200, 100.0, r), Est::Pleine(r));
        // the week is full: the 5 h cannot move any more
        assert_eq!(estimer(&pts, d + 7200, (20.0, r), (100.0, R7)), (Est::Bloquee, Est::Pleine(R7)));
    }

    #[test]
    fn remise_en_avance_et_vieux_chiffres() {
        let f = std::env::temp_dir().join(format!("claude-usage-est-{}", std::process::id()));
        let t = R7 - 5 * 86400;
        let l = |dt: i64, u5: i64, u7: i64| format!("{}\t{u5}\t{}\t{u7}\t{R7}\n", t + dt, t + 18000);
        fs::write(&f, [l(0, 79, 99), l(300, 1, 0), l(420, 1, 99), l(720, 7, 1), l(1260, 7, 99), l(1560, 16, 2)].concat()).unwrap();
        let v: Vec<f64> = lire(&f).iter().map(|p| p.u7).collect();
        let _ = fs::remove_file(&f);
        assert_eq!(v, [99.0, 0.0, 1.0, 2.0]);
        // a PC back from a night: a real jump, no early reset before it
        assert!(!perime(19.0, 44.0, 11.0 * 3600.0) && perime(14.0, 99.0, 600.0));
    }

    #[test]
    fn mots_simples() {
        // jeu. 24/12/2026 17:00
        let t = R7 - 5 * 86400 + 3600;
        assert_eq!(court(Est::Atteinte(t + 4 * 3600 + 500), t, false), "vers 21 h");
        assert_eq!(court(Est::Atteinte(t + 2400), t, false), "vers 17 h 45");
        assert_eq!(court(Est::Atteinte(t + 34 * 3600), t, true), "dans la nuit de vendredi à samedi");
        assert_eq!(court(Est::Atteinte(t + 30 * 3600 + 1800), t, true), "dans la nuit de vendredi à samedi");
        assert_eq!(court(Est::Atteinte(t + 20 * 3600), t, true), "vendredi après-midi");
        assert_eq!(court(Est::Atteinte(t + 3 * 3600), t, true), "ce soir");
        assert_eq!(court(Est::Atteinte(t + 10 * 3600), t, true), "cette nuit");
        assert_eq!(court(Est::Atteinte(t + 17 * 3600), t, true), "vendredi matin");
        assert_eq!(court(Est::Atteinte(t + 70 * 3600), t, true), "plutôt dimanche");
        assert_eq!(phrase(Est::Pas(R7), t, true), "Semaine : à ce rythme, pas pleine avant la remise à zéro, mardi à 16 h.");
    }
}
