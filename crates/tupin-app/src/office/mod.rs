//! O escritório dos agentes: um só lugar para todos os projetos.
//!
//! Cada gesto vem de um evento real da sessão. O que é só decoração (capivara, fogo, vapor)
//! não representa agente nenhum.

mod canvas;
mod people;
mod room;
pub mod view;

use canvas::{Canvas, mix};
use people::{Arms, Legs, Look, Pose, seed};
use room::{DESKS, H, Mood, SEAT, Screen, W};
use std::time::{Duration, Instant};
use tupin_core::agent::{Activity, Actor, MAIN};
use tupin_core::theme::Palette;

/// Quadros por segundo da simulação.
pub const FPS: u64 = 16;
/// Corredores por onde se anda, acima, entre e abaixo das fileiras de mesas.
const AISLES: [i32; 3] = [118, 168, 218];
const PASSAGES: [i32; 2] = [14, 302];
const DOOR: (f32, f32) = (22., 112.);

pub type Key = (u64, String);

/// Retrato de um agente num instante, entregue pela sessão.
pub struct Worker<'a> {
    pub session: u64,
    pub project: &'a str,
    pub actor: &'a Actor,
    pub building: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Desk,
    /// Ao lado da mesa, chamando você.
    Front,
    Shelf,
    Globe,
    Sofa(usize),
    Coffee,
    Dance(usize),
    /// Sem mesa livre: trabalha sentado no chão.
    Floor(usize),
    Door,
}

pub struct Guest {
    pub key: Key,
    pub name: &'static str,
    pub project: String,
    pub role: String,
    pub activity: Activity,
    pub detail: String,
    pub since: Instant,
    look: Look,
    seed: u64,
    desk: Option<usize>,
    place: Place,
    pub x: f32,
    pub y: f32,
    path: Vec<(f32, f32)>,
    gaze: i32,
    back: bool,
    finished: Option<Instant>,
    leaving: bool,
}

impl Guest {
    pub fn walking(&self) -> bool {
        !self.path.is_empty()
    }
    pub fn color(&self) -> u32 {
        self.look.color()
    }
    /// Mesa em que está sentado agora.
    pub fn seated_at(&self) -> Option<usize> {
        self.desk.filter(|_| self.place == Place::Desk && !self.walking())
    }
    pub fn is_main(&self) -> bool {
        self.key.1 == MAIN
    }
}

struct Pet {
    x: f32,
    y: f32,
    to: (f32, f32),
    flip: bool,
    /// Quadros até decidir de novo.
    rest: u64,
    loved: u64,
}

pub struct Office {
    pub guests: Vec<Guest>,
    pet: Pet,
    pub tick: u64,
    pub music: bool,
    hour: f32,
    building: bool,
    started: bool,
    back: Option<(&'static str, Canvas)>,
    lights: Option<(LightKey, Vec<[u8; 4]>)>,
    frame: Canvas,
    still: Option<Vec<(Key, Activity, i32, i32)>>,
}

type LightKey = ([Screen; 8], &'static str);

impl Default for Office {
    fn default() -> Self {
        Office {
            guests: vec![],
            pet: Pet { x: 352., y: 130., to: (352., 130.), flip: false, rest: 200, loved: 0 },
            tick: 0,
            music: false,
            hour: 14.,
            building: false,
            started: false,
            back: None,
            lights: None,
            frame: Canvas::new(W, H),
            still: None,
        }
    }
}

fn aisle_of(y: f32) -> usize {
    if y < 143. { 0 } else if y < 193. { 1 } else { 2 }
}

/// Caminho pelos corredores, sem atravessar as mesas.
fn route(from: (f32, f32), to: (f32, f32), to_aisle: usize) -> Vec<(f32, f32)> {
    let lounge = |x: f32| x > 296.;
    if lounge(from.0) && lounge(to.0) {
        return vec![(from.0, to.1.max(116.)), to];
    }
    let start = aisle_of(from.1);
    let a = AISLES[start] as f32;
    let b = AISLES[to_aisle] as f32;
    let mut path = vec![(from.0, a)];
    if start != to_aisle {
        let via = if lounge(to.0) || lounge(from.0) {
            PASSAGES[1]
        } else {
            *PASSAGES.iter().min_by_key(|p| (from.0 as i32 - **p).abs() + (to.0 as i32 - **p).abs()).unwrap()
        } as f32;
        path.extend([(via, a), (via, b)]);
    }
    path.extend([(to.0, b), to]);
    path
}

impl Office {
    fn spot(&self, g: &Guest, p: Place) -> ((f32, f32), usize) {
        let desk = g.desk.map(|d| (DESKS[d], usize::from(DESKS[d].1 > 160)));
        match p {
            Place::Desk => {
                let ((x, y), row) = desk.unwrap_or(((24, 218), 2));
                (((x + SEAT) as f32, y as f32), row)
            }
            Place::Front => {
                let ((x, y), row) = desk.unwrap_or(((60, 214), 1));
                (((x + room::DESK_W + 7) as f32, (y + 16) as f32), row + 1)
            }
            Place::Shelf => ((58. + (g.seed % 3) as f32 * 15., 111.), 0),
            Place::Globe => ((346., 112.), 0),
            Place::Coffee => ((362., 114.), 0),
            Place::Sofa(i) => ((339. + i as f32 * 19., 184.), 2),
            Place::Dance(i) => ((330. + (i % 4) as f32 * 20., 224. + (i / 4) as f32 * 8.), 2),
            Place::Floor(i) => ((40. + (i % 8) as f32 * 32., 231.), 2),
            Place::Door => (DOOR, 0),
        }
    }

    /// Para onde a atividade leva. Trocas rápidas de ferramenta não fazem ninguém correr.
    fn wish(&self, g: &Guest) -> Place {
        let age = g.since.elapsed();
        let long = age > Duration::from_millis(2500);
        if g.leaving {
            return Place::Door;
        }
        let rest = |n: usize| {
            let taken = |p: Place| self.guests.iter().any(|o| o.key != g.key && o.place == p);
            let sofa = (0..3).map(Place::Sofa).find(|p| !taken(*p));
            if self.music {
                (0..8).map(Place::Dance).find(|p| !taken(*p)).unwrap_or(Place::Dance(n))
            } else if g.seed.is_multiple_of(3) && !taken(Place::Coffee) {
                Place::Coffee
            } else {
                sofa.unwrap_or(Place::Dance(n))
            }
        };
        match g.activity {
            Activity::Waiting => Place::Front,
            Activity::Reading if long => Place::Shelf,
            Activity::Web if long => Place::Globe,
            Activity::Done | Activity::Idle if long => {
                // quem já descansa só muda de lugar se a música começar ou parar
                match g.place {
                    Place::Dance(_) if self.music => g.place,
                    Place::Sofa(_) | Place::Coffee if !self.music => g.place,
                    _ => rest((g.seed % 8) as usize),
                }
            }
            // logo depois de mudar de atividade, termina de chegar onde ia
            _ if age < Duration::from_millis(900) && g.walking() => g.place,
            _ => match g.desk {
                Some(_) => Place::Desk,
                None => Place::Floor((g.seed % 8) as usize),
            },
        }
    }

    /// Atualiza quem está aqui e avança um quadro. `true` enquanto algum agente se mexe.
    pub fn step(&mut self, workers: &[Worker], hour: f32) -> bool {
        self.tick += 1;
        self.hour = hour;
        let mut moving = false;
        for w in workers {
            let key = (w.session, w.actor.id.clone());
            let at = self.guests.iter().position(|g| g.key == key);
            let main = w.actor.id == MAIN;
            let i = match at {
                Some(i) => i,
                // subagente que já terminou não volta a entrar
                None if !main && w.actor.finished.is_some() => continue,
                None => {
                    let s = seed(&format!("{}/{}", key.0, key.1));
                    let name = people::name(s, |n| self.guests.iter().any(|g| g.name == n));
                    self.guests.push(Guest {
                        name,
                        look: Look::new(s),
                        seed: s >> 3,
                        project: w.project.to_string(),
                        role: w.actor.name.clone(),
                        activity: w.actor.activity,
                        detail: String::new(),
                        since: w.actor.since,
                        desk: None,
                        place: Place::Door,
                        x: DOOR.0,
                        y: DOOR.1,
                        path: vec![],
                        gaze: 1,
                        back: false,
                        finished: None,
                        leaving: false,
                        key,
                    });
                    self.guests.len() - 1
                }
            };
            let g = &mut self.guests[i];
            if g.activity != w.actor.activity {
                g.activity = w.actor.activity;
                g.since = w.actor.since;
            }
            let detail = if w.actor.detail.is_empty() { &w.actor.task } else { &w.actor.detail };
            if g.detail != *detail {
                g.detail.clone_from(detail);
            }
            g.finished = w.actor.finished;
            g.leaving = !main && g.finished.is_some_and(|f| f.elapsed() > Duration::from_millis(3500));
        }
        self.building = workers.iter().any(|w| w.building && w.actor.activity != Activity::Idle);
        for g in &mut self.guests {
            if !workers.iter().any(|w| (w.session, &w.actor.id) == (g.key.0, &g.key.1)) {
                g.leaving = true;
            }
        }
        let gone = |g: &Guest| g.leaving && g.place == Place::Door && !g.walking();
        self.guests.retain(|g| !gone(g));

        for i in 0..self.guests.len() {
            if self.guests[i].desk.is_none() && !self.guests[i].leaving {
                let free = (0..DESKS.len()).find(|d| !self.guests.iter().any(|g| g.desk == Some(*d)));
                self.guests[i].desk = free;
            }
            let g = &self.guests[i];
            let place = self.wish(g);
            if place != g.place {
                let (to, aisle) = self.spot(g, place);
                let path = route((g.x, g.y), to, aisle);
                let g = &mut self.guests[i];
                g.place = place;
                g.path = path;
                if !self.started {
                    // ao abrir a IDE todo mundo já está no lugar
                    (g.x, g.y) = to;
                    g.path.clear();
                }
                if g.leaving {
                    g.desk = None;
                }
            }
            let g = &mut self.guests[i];
            let mut budget = if g.leaving { 2.8 } else { 2.4 };
            while budget > 0. {
                let Some(&(tx, ty)) = g.path.first() else { break };
                let (dx, dy) = (tx - g.x, ty - g.y);
                let dist = dx.hypot(dy);
                if dist <= budget {
                    (g.x, g.y) = (tx, ty);
                    g.path.remove(0);
                    budget -= dist.max(0.01);
                    continue;
                }
                g.x += dx / dist * budget;
                g.y += dy / dist * budget;
                g.back = dy < -dx.abs();
                g.gaze = if dx.abs() > dy.abs() { dx.signum() as i32 } else { 0 };
                break;
            }
            moving |= g.walking() || !matches!(g.activity, Activity::Idle) || g.since.elapsed() < Duration::from_secs(8);
            if !g.walking() {
                g.back = matches!(g.place, Place::Shelf);
                g.gaze = match g.place {
                    Place::Desk => 1,
                    Place::Globe | Place::Coffee => -1,
                    Place::Front => 0,
                    _ => [0, 0, 1, -1][((self.tick / 40 + g.seed) % 4) as usize],
                };
            }
        }
        self.started = true;
        self.walk_pet();
        moving
    }

    /// Com animações desligadas, leva todos direto ao destino. `true` se alguém mudou.
    pub fn settle(&mut self, workers: &[Worker], hour: f32) -> bool {
        let look = |o: &Self| o.guests.iter().map(|g| (g.key.clone(), g.activity, g.x as i32, g.y as i32)).collect::<Vec<_>>();
        let before = self.still.take();
        let tick = self.tick;
        for _ in 0..400 {
            if !self.guests.iter().any(Guest::walking) {
                break;
            }
            self.step(workers, hour);
        }
        let now = look(self);
        let changed = before.as_ref() != Some(&now);
        if !changed {
            self.tick = tick;
        }
        self.still = Some(now);
        changed
    }

    fn walk_pet(&mut self) {
        let p = &mut self.pet;
        let (dx, dy) = (p.to.0 - p.x, p.to.1 - p.y);
        let d = dx.hypot(dy);
        if d > 1. {
            p.x += dx / d * 0.7;
            p.y += dy / d * 0.7;
            if dx.abs() > 1. {
                p.flip = dx < 0.;
            }
        } else if p.rest > 0 {
            p.rest -= 1;
        } else {
            let spots = [(352., 130.), (200., 168.), (310., 214.), (70., 168.), (396., 190.), (150., 216.), (352., 130.)];
            p.to = spots[(seed(&self.tick.to_string()) % spots.len() as u64) as usize];
            p.rest = 160 + seed(&format!("r{}", self.tick)) % 320;
        }
    }

    /// Clique em coordenadas do quadro.
    pub fn hit(&mut self, x: f32, y: f32) -> Option<Key> {
        let found = self
            .guests
            .iter()
            .filter(|g| (g.x - x).abs() < 9. && (g.y - 26. ..g.y + 3.).contains(&y))
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .map(|g| g.key.clone());
        if found.is_none() && (self.pet.x - x).abs() < 12. && (self.pet.y - 14. ..self.pet.y + 2.).contains(&y) {
            self.pet.loved = self.tick + 28;
        }
        found
    }

    pub fn guest(&self, key: &Key) -> Option<&Guest> {
        self.guests.iter().find(|g| g.key == *key)
    }

    fn screens(&self) -> [Screen; 8] {
        let mut out = [Screen::Off; 8];
        for g in &self.guests {
            let Some(d) = g.desk else { continue };
            out[d] = match g.activity {
                Activity::Writing => Screen::Code,
                Activity::Running => Screen::Shell,
                Activity::Web => Screen::Page,
                Activity::Error => Screen::Error,
                Activity::Thinking | Activity::Delegating | Activity::Waiting => Screen::Plan,
                Activity::Reading => Screen::Page,
                Activity::Done | Activity::Idle => Screen::Idle,
            };
        }
        out
    }

    /// Compõe o quadro inteiro.
    pub fn compose(&mut self, p: &'static Palette, selected: Option<&Key>) -> &Canvas {
        let screens = self.screens();
        let mood = Mood {
            tick: self.tick,
            hour: self.hour,
            music: self.music,
            building: self.building,
            shell: self.guests.iter().any(|g| g.activity == Activity::Running),
            web: self.guests.iter().any(|g| g.place == Place::Globe && !g.walking()),
            palette: p,
        };
        if self.back.as_ref().is_none_or(|b| b.0 != p.id) {
            self.back = Some((p.id, room::background(p)));
        }
        let mut c = std::mem::replace(&mut self.frame, Canvas::new(0, 0));
        c.px.copy_from_slice(&self.back.as_ref().unwrap().1.px);
        room::wall(&mut c, &mood);
        people::cat(&mut c, 62, 30, self.tick);

        // do fundo para a frente
        enum Item<'a> {
            Guest(&'a Guest),
            Chair(usize),
            Desk(usize),
            Sofa,
            Table,
            Player,
            Lamp,
            Plant(i32, i32),
            Pet,
        }
        let mut items: Vec<(i32, Item)> = vec![
            (172, Item::Sofa),
            (208, Item::Table),
            (160, Item::Player),
            (181, Item::Lamp),
            (116, Item::Plant(288, 116)),
            (230, Item::Plant(408, 230)),
            (228, Item::Plant(10, 228)),
            (self.pet.y as i32, Item::Pet),
        ];
        for (d, (_, y)) in DESKS.iter().enumerate() {
            items.push((y - 2, Item::Chair(d)));
            items.push((y + 2, Item::Desk(d)));
        }
        items.extend(self.guests.iter().map(|g| (g.y as i32, Item::Guest(g))));
        items.sort_by_key(|i| i.0);
        for (_, item) in &items {
            match item {
                Item::Chair(d) => {
                    let col = self.guests.iter().find(|g| g.desk == Some(*d)).map_or(0x6b5a70, |g| g.look.color());
                    room::chair(&mut c, DESKS[*d], mix(col, 0x4a3a52, 0.45));
                }
                Item::Desk(d) => {
                    let busy = self.guests.iter().any(|g| {
                        g.seated_at() == Some(*d) && matches!(g.activity, Activity::Writing | Activity::Running)
                    });
                    room::desk(&mut c, *d, screens[*d], busy, self.tick);
                }
                Item::Sofa => room::sofa(&mut c, p.accent),
                Item::Table => room::low_table(&mut c, self.tick),
                Item::Player => room::turntable(&mut c, &mood),
                Item::Lamp => room::floor_lamp(&mut c),
                Item::Plant(x, y) => room::big_plant(&mut c, *x, *y, self.tick),
                Item::Pet => {
                    let pet = &self.pet;
                    let walking = (pet.to.0 - pet.x).hypot(pet.to.1 - pet.y) > 1.;
                    let asleep = !walking && pet.loved < self.tick && pet.rest > 60;
                    people::capybara(&mut c, pet.x as i32, pet.y as i32, pet.flip, self.tick, walking, asleep);
                }
                Item::Guest(g) => self.person(&mut c, g, selected == Some(&g.key), p),
            }
        }
        self.relight(&mut c, screens, &mood);
        // sinais ficam por cima da luz, para ler bem à noite
        for g in &self.guests {
            self.signal(&mut c, g, p);
        }
        if self.pet.loved > self.tick {
            let k = (28 - (self.pet.loved - self.tick) as i32) / 3;
            heart(&mut c, self.pet.x as i32, self.pet.y as i32 - 18 - k);
        }
        self.frame = c;
        &self.frame
    }

    fn person(&self, c: &mut Canvas, g: &Guest, selected: bool, p: &Palette) {
        let f = self.tick + g.seed % 50;
        let (x, y) = (g.x.round() as i32, g.y.round() as i32);
        let age = g.since.elapsed();
        let party = g.activity == Activity::Done && age < Duration::from_millis(3200);
        let breathe = i32::from(f / 12 % 2 == 1);
        let mut pose = Pose {
            legs: Legs::Stand,
            arms: Arms::Down,
            back: g.back,
            gaze: g.gaze,
            eyes_closed: f % 56 < 3,
            bob: 0,
        };
        if g.walking() {
            pose.legs = Legs::Walk(f);
        } else {
            match g.place {
                Place::Desk | Place::Floor(_) => {
                    pose.legs = if g.place == Place::Desk { Legs::Desk } else { Legs::Sofa };
                    pose.bob = breathe;
                    pose.arms = match g.activity {
                        Activity::Writing | Activity::Running => Arms::Type(f),
                        Activity::Reading => Arms::Book(f),
                        Activity::Web => Arms::Chin,
                        Activity::Thinking => if (f / 60).is_multiple_of(2) { Arms::Chin } else { Arms::Type(f / 3) },
                        Activity::Delegating => if (f / 10).is_multiple_of(3) { Arms::Raise(f) } else { Arms::Down },
                        Activity::Error => Arms::Face,
                        _ => Arms::Mug(f),
                    };
                    if g.activity == Activity::Thinking && (f / 60).is_multiple_of(2) {
                        pose.gaze = [1, 0, -1, 0][(f / 15 % 4) as usize];
                    }
                }
                Place::Front => {
                    pose.arms = Arms::Raise(f);
                    pose.bob = -[0, 1, 2, 1, 0, 0, 0, 0][(f / 2 % 8) as usize];
                }
                Place::Shelf => {
                    // procura na estante e depois folheia virado para cá
                    if f / 48 % 2 == 1 {
                        pose.back = false;
                        pose.arms = Arms::Book(f);
                    }
                }
                Place::Globe => pose.arms = Arms::Chin,
                Place::Coffee => {
                    pose.arms = Arms::Mug(f);
                    pose.bob = 0;
                }
                Place::Sofa(_) => {
                    pose.legs = Legs::Sofa;
                    pose.bob = breathe;
                    if age > Duration::from_secs(25) && !g.seed.is_multiple_of(2) {
                        pose.eyes_closed = true;
                    } else {
                        pose.arms = if g.seed.is_multiple_of(2) { Arms::Book(f) } else { Arms::Mug(f) };
                    }
                }
                Place::Dance(_) => {
                    let beat = f / 3;
                    pose.legs = if self.music { Legs::Walk(beat * 2) } else { Legs::Stand };
                    pose.gaze = if (beat / 4).is_multiple_of(2) { 1 } else { -1 };
                    if self.music && (beat / 8 + g.seed).is_multiple_of(3) {
                        pose.arms = Arms::Cheer;
                        pose.legs = Legs::Stand;
                        pose.bob = -((beat % 2) as i32);
                    }
                }
                Place::Door => {}
            }
            if party {
                pose.arms = Arms::Cheer;
                pose.bob = -[0, 2, 3, 2][(f / 2 % 4) as usize];
                pose.back = false;
            }
        }
        if pose.legs != Legs::Desk {
            c.shadow(x, y, 7, 2);
            if selected {
                c.oval(x, y, 9, 3, |c, px, py| c.tint(px, py, p.accent, 0.7));
            }
        }
        people::draw(c, &g.look, x, y, pose);
    }

    /// Balões e efeitos sobre a cabeça.
    fn signal(&self, c: &mut Canvas, g: &Guest, p: &Palette) {
        if g.walking() {
            return;
        }
        let f = self.tick + g.seed % 50;
        let (x, y) = (g.x.round() as i32, g.y.round() as i32 - 25);
        let age = g.since.elapsed();
        match g.activity {
            Activity::Thinking => {
                let n = (f / 5 % 4) as i32;
                bubble(c, x + 5, y - 8, 13, 0xfffaf0);
                for i in 0..n.min(3) {
                    c.rect(x + 7 + i * 3, y - 5, 2, 2, 0x57506b);
                }
            }
            Activity::Waiting => {
                let up = (f / 4 % 2) as i32;
                bubble(c, x - 5, y - 13 - up, 9, p.accent);
                c.rect(x - 2, y - 12 - up, 3, 4, 0xffffff);
                c.rect(x - 2, y - 7 - up, 3, 2, 0xffffff);
            }
            Activity::Delegating => {
                bubble(c, x + 5, y - 8, 12, 0xfffaf0);
                for (i, col) in [0xe07a5f, 0x6d83c4].into_iter().enumerate() {
                    let i = i as i32;
                    c.rect(x + 7 + i * 5, y - 7, 3, 3, col);
                    c.rect(x + 6 + i * 5, y - 4, 4, 2, col);
                }
            }
            Activity::Error => {
                c.disc(x - 2, y - 5, 5, 3, 0x6b6a80);
                c.disc(x + 4, y - 4, 5, 3, 0x57566b);
                for i in 0..3u64 {
                    let k = ((f / 2 + i * 3) % 7) as i32;
                    c.rect(x - 5 + i as i32 * 5, y - 1 + k, 1, 2, 0x8cc8f0);
                }
            }
            Activity::Done if age < Duration::from_millis(3200) => {
                let t = age.as_millis() as i32 / 60;
                for i in 0..16i32 {
                    let s = seed(&format!("c{i}"));
                    let dx = (s % 34) as i32 - 17;
                    let dy = -14 + (t + (s >> 8) as i32 % 10) * (1 + i % 2) / 2;
                    if dy < 26 {
                        let col = [0xffd166, 0xe07a5f, 0x81b29a, 0x6d83c4, 0xc77dba][i as usize % 5];
                        c.rect(x + dx * t.min(10) / 10, y + dy, 2, 1 + (t + i) % 2, col);
                    }
                }
            }
            Activity::Idle | Activity::Done
                if matches!(g.place, Place::Sofa(_)) && age > Duration::from_secs(25) && !g.seed.is_multiple_of(2) =>
            {
                for i in 0..2 {
                    let k = ((f / 3 + i * 8) % 16) as i32;
                    let (zx, zy, w) = (x + 7 + k / 3, y + 4 - k, 3 + k / 8);
                    c.rect(zx, zy, w, 1, 0xfffaf0);
                    c.dot(zx + w - 2, zy + 1, 0xfffaf0);
                    c.rect(zx, zy + 2, w, 1, 0xfffaf0);
                }
            }
            _ => {}
        }
    }

    /// Luz ambiente pela hora, focos quentes e o fogo tremendo.
    fn relight(&mut self, c: &mut Canvas, screens: [Screen; 8], m: &Mood) {
        let night = m.night();
        let key = (screens, m.palette.id);
        if self.lights.as_ref().is_none_or(|l| l.0 != key) {
            let mut spots = vec![];
            room::lights(&screens, m, &mut spots);
            let mut map = vec![[0u8; 4]; (W * H) as usize];
            let fall = |x: i32, y: i32, cx: i32, cy: i32, r: i32| {
                let d = ((x - cx) as f32).hypot((y - cy) as f32 * 1.25) / r as f32;
                (1. - d).max(0.)
            };
            for y in 0..H {
                for x in 0..W {
                    let mut rgb = [0f32; 3];
                    for &(cx, cy, r, col) in &spots {
                        if (x - cx).abs() > r || (y - cy).abs() > r {
                            continue;
                        }
                        let k = fall(x, y, cx, cy, r);
                        for (i, v) in rgb.iter_mut().enumerate() {
                            *v += k * (col >> (16 - i * 8) & 255) as f32 / 255.;
                        }
                    }
                    // degraus com pontilhado, como em pixel art
                    const BAYER: [f32; 4] = [0., 0.5, 0.75, 0.25];
                    let dither = BAYER[((x & 1) + (y & 1) * 2) as usize];
                    let step = |v: f32| ((v.min(1.) * 7. + dither).floor() / 7. * 255.).min(255.) as u8;
                    let fire = fall(x, y, 397, 100, 92);
                    map[(y * W + x) as usize] = [step(rgb[0]), step(rgb[1]), step(rgb[2]), step(fire)];
                }
            }
            self.lights = Some((key, map));
        }
        let map = &self.lights.as_ref().unwrap().1;
        let flicker = 0.75 + 0.12 * (m.tick as f32 * 0.9).sin() + 0.08 * (m.tick as f32 * 2.3).sin();
        // de dia quase não há perda; à noite sobra um azul frio
        let ambient = [1. - 0.42 * night, 1. - 0.46 * night, 1. - 0.3 * night];
        let power = 0.1 + 0.72 * night;
        for (px, l) in c.px.iter_mut().zip(map) {
            let fire = l[3] as f32 / 255. * flicker * (0.18 + 0.75 * night);
            let warm = [fire, fire * 0.6, fire * 0.28];
            let mut out = 0;
            for i in 0..3 {
                let s = 16 - i * 8;
                let v = (*px >> s & 255) as f32;
                let k = ambient[i] + l[i] as f32 / 255. * power + warm[i];
                out |= ((v * k).min(255.) as u32) << s;
            }
            *px = out;
        }
        // sol entrando pela janela
        if night < 0.3 {
            for i in 0..44 {
                for (a, w) in [(166, 36), (209, 36), (250, 36)] {
                    c.shade(a - i / 2, room::FLOOR + i, w, 1, 0xfff0b8, 0.13 * (1. - i as f32 / 44.) * (1. - night * 3.));
                }
            }
        }
        // o que emite luz não escurece
        if night > 0. {
            for (n, (x, y)) in DESKS.iter().enumerate() {
                if screens[n] != Screen::Off {
                    c.shade(x + 34, y - 19, 17, 11, 0xffffff, 0.1 * night);
                }
            }
        }
    }
}

fn bubble(c: &mut Canvas, x: i32, y: i32, w: i32, col: u32) {
    let out = 0x2a1c2e;
    c.rect(x, y - 1, w, 9, out);
    c.rect(x - 1, y, w + 2, 7, out);
    c.rect(x + 2, y + 7, 4, 3, out);
    c.rect(x, y, w, 7, col);
    c.rect(x + 3, y + 7, 2, 2, col);
}

fn heart(c: &mut Canvas, x: i32, y: i32) {
    const HEART: [&str; 6] = [".oo.oo.", "oroorro", "orrrrro", ".orrro.", "..oro..", "...o..."];
    c.art(x - 3, y, false, &HEART, |ch, _, _| Some(if ch == b'r' { 0xff5c7a } else { 0x5a1c2e }));
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn actor(id: &str, activity: Activity, secs: u64) -> Actor {
        Actor {
            id: id.into(),
            name: if id == MAIN { "Claude".into() } else { "Explore".into() },
            task: "Mapear o tema".into(),
            activity,
            detail: "sections/product.liquid".into(),
            since: Instant::now() - Duration::from_secs(secs),
            finished: None,
        }
    }

    pub fn crew(list: &[Actor]) -> Vec<Worker<'_>> {
        list.iter().map(|actor| Worker { session: 1, project: "loja", actor, building: true }).collect()
    }

    #[test]
    fn people_reach_their_place_without_crossing_desks() {
        use Activity::*;
        let mut o = Office::default();
        o.step(&[], 12.);
        let plan = [Writing, Waiting, Reading, Web, Idle, Writing, Running, Waiting, Done];
        for round in 0..plan.len() {
            let list: Vec<_> = (0..9).map(|i| actor(&format!("a{i}"), plan[(i + round) % plan.len()], 5)).collect();
            for _ in 0..500 {
                o.step(&crew(&list), 12.);
                for g in o.guests.iter().filter(|g| g.walking()) {
                    for (n, (x, y)) in DESKS.iter().enumerate() {
                        let own = g.desk == Some(n);
                        let inside = g.x > *x as f32 + 1. && g.x < (x + room::DESK_W) as f32 - 1.;
                        let over = g.y > *y as f32 + 1. && g.y < *y as f32 + 13.;
                        assert!(own || !(inside && over), "{} atravessou a mesa {n}", g.name);
                    }
                }
            }
            assert!(o.guests.iter().all(|g| !g.walking()), "alguém não chegou");
        }
    }

    #[test]
    fn finished_subagents_leave_and_free_the_desk() {
        let mut o = Office::default();
        let mut sub = actor("s", Activity::Writing, 1);
        o.step(&crew(&[actor(MAIN, Activity::Writing, 1), sub.clone()]), 12.);
        assert_eq!(o.guests.len(), 2);
        sub.activity = Activity::Done;
        sub.finished = Some(Instant::now() - Duration::from_secs(10));
        for _ in 0..400 {
            o.step(&crew(&[actor(MAIN, Activity::Writing, 1), sub.clone()]), 12.);
        }
        assert_eq!(o.guests.len(), 1);
    }

    #[test]
    fn every_pose_draws() {
        let mut c = Canvas::new(400, 140);
        c.rect(0, 0, 400, 140, 0xb27c4c);
        for i in 0..64 {
            let pose = Pose {
                legs: [Legs::Stand, Legs::Walk(i), Legs::Sofa][(i % 3) as usize],
                arms: [Arms::Down, Arms::Type(i), Arms::Raise(i), Arms::Cheer, Arms::Book(i), Arms::Mug(i + 20), Arms::Face, Arms::Chin][(i % 8) as usize],
                back: i % 16 == 8,
                gaze: (i % 3) as i32 - 1,
                eyes_closed: i % 11 == 5,
                bob: 0,
            };
            people::draw(&mut c, &Look::new(seed(&format!("p{i}"))), 14 + (i % 16) as i32 * 24, 32 + (i / 16) as i32 * 34, pose);
        }
        if let Some(dir) = std::env::var_os("TUPIN_PREVIEW") {
            let img = image::RgbImage::from_fn(1600, 560, |x, y| {
                let p = c.px[(y / 4 * 400 + x / 4) as usize].to_be_bytes();
                image::Rgb([p[1], p[2], p[3]])
            });
            img.save(std::path::PathBuf::from(dir).join("people.png")).unwrap();
        }
    }

    /// `TUPIN_PREVIEW=pasta cargo test` grava imagens do escritório para revisão visual.
    #[test]
    fn composes_every_mood() {
        use Activity::*;
        let list = [
            actor(MAIN, Writing, 5),
            actor("b", Running, 5),
            actor("c", Thinking, 5),
            actor("d", Waiting, 5),
            actor("e", Reading, 5),
            actor("f", Idle, 60),
            actor("g", Idle, 60),
            actor("h", Error, 9),
            actor("i", Done, 1),
        ];
        let out = std::env::var_os("TUPIN_PREVIEW").map(std::path::PathBuf::from);
        for (name, hour, music, id) in
            [("dia", 11., false, "tupi-noite"), ("tarde", 18.5, true, "catppuccin-latte"), ("noite", 22., true, "tupi-noite")]
        {
            let mut o = Office { music, ..Default::default() };
            for _ in 0..40 {
                o.step(&crew(&list), hour);
            }
            let c = o.compose(tupin_core::theme::get(id), None);
            assert!(c.px.iter().any(|p| *p != 0));
            if let Some(dir) = &out {
                let img = image::RgbImage::from_fn(W as u32 * 3, H as u32 * 3, |x, y| {
                    let p = c.px[(y / 3 * W as u32 + x / 3) as usize].to_be_bytes();
                    image::Rgb([p[1], p[2], p[3]])
                });
                img.save(dir.join(format!("office-{name}.png"))).unwrap();
            }
        }
    }
}
