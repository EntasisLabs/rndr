//! A force-directed layout: nodes push each other apart, links pull toward
//! a rest length, a faint pull keeps the whole from drifting, and the system
//! cools until it sleeps. A node held under the pointer is pinned; while any
//! node is pinned the layout stays warm and loose links slacken so the rest
//! of the graph follows without bunching back up.
//!
//! The layout knows only ids, radii, masses and link numbers. What a node or
//! link means, and therefore how long and strong a link is, is the host's.
//! One [`ForceLayout::tick`] is one step at about 60 per second.

use std::collections::HashMap;

/// A node as the layout sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutNode {
    /// Stable id; positions carry over between [`ForceLayout::set_graph`]
    /// calls by id.
    pub id: String,
    /// Radius in content points: keeps neighbors from crowding it.
    pub radius: f64,
    /// Inertia and charge. Heavier nodes push harder and move less.
    pub mass: f64,
    /// Where a node new to the layout starts. Without one it starts on a
    /// ring around the middle.
    pub seed: Option<[f64; 2]>,
}

/// A link as the layout sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutLink {
    /// Id of one end.
    pub from: String,
    /// Id of the other end.
    pub to: String,
    /// Rest length in content points.
    pub distance: f64,
    /// How hard it pulls toward its rest length, from 0 to about 0.5.
    pub strength: f64,
    /// Its strength while a node is held: `1` keeps it, `0` lets it go
    /// slack, so loose relationships do not drag the graph back together.
    pub while_dragging: f64,
}

/// The layout's constants. The defaults settle a few hundred nodes in a
/// couple of seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ForceSettings {
    /// Below this temperature, with nothing pinned, the layout sleeps.
    pub alpha_min: f64,
    /// Share of the temperature lost each tick.
    pub alpha_decay: f64,
    /// Share of velocity kept each tick.
    pub velocity_decay: f64,
    /// Pull toward the middle of the area, only enough to stop drift.
    pub center_strength: f64,
    /// Repulsion between nodes.
    pub charge: f64,
    /// Side of the grid cells repulsion is reckoned in; nodes further apart
    /// than about a cell do not push each other.
    pub cell: f64,
    /// Lowest temperature while a node is pinned.
    pub drag_alpha_floor: f64,
}

impl Default for ForceSettings {
    fn default() -> Self {
        Self {
            alpha_min: 0.02,
            alpha_decay: 0.032,
            velocity_decay: 0.84,
            center_strength: 0.0006,
            charge: 560.0,
            cell: 72.0,
            drag_alpha_floor: 0.18,
        }
    }
}

#[derive(Debug, Clone)]
struct Body {
    id: String,
    radius: f64,
    mass: f64,
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    pin: Option<[f64; 2]>,
}

#[derive(Debug, Clone)]
struct Link {
    from: usize,
    to: usize,
    distance: f64,
    strength: f64,
    while_dragging: f64,
}

/// A force-directed layout. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct ForceLayout {
    /// The constants it runs with.
    pub settings: ForceSettings,
    bodies: Vec<Body>,
    index: HashMap<String, usize>,
    links: Vec<Link>,
    size: [f64; 2],
    alpha: f64,
}

impl Default for ForceLayout {
    fn default() -> Self {
        Self::new()
    }
}

impl ForceLayout {
    /// An empty, sleeping layout.
    pub fn new() -> Self {
        Self {
            settings: ForceSettings::default(),
            bodies: Vec::new(),
            index: HashMap::new(),
            links: Vec::new(),
            size: [800.0, 600.0],
            alpha: 0.0,
        }
    }

    /// Replaces the nodes and links, laid out in an area of `size`. Nodes
    /// already present keep their positions and pins; new ones start at
    /// their seed or on a ring. Links to unknown ids are dropped. Wakes the
    /// layout.
    pub fn set_graph(&mut self, nodes: &[LayoutNode], links: &[LayoutLink], size: [f64; 2]) {
        self.size = [size[0].max(120.0), size[1].max(120.0)];
        let mut old: HashMap<String, Body> =
            self.bodies.drain(..).map(|b| (b.id.clone(), b)).collect();
        let total = nodes.len();
        for (i, node) in nodes.iter().enumerate() {
            let body = match old.remove(&node.id) {
                Some(mut kept) => {
                    kept.radius = node.radius;
                    kept.mass = node.mass;
                    kept
                }
                None => {
                    let [x, y] = node.seed.unwrap_or_else(|| self.ring(i, total));
                    Body {
                        id: node.id.clone(),
                        radius: node.radius,
                        mass: node.mass,
                        x,
                        y,
                        vx: 0.0,
                        vy: 0.0,
                        pin: None,
                    }
                }
            };
            self.bodies.push(body);
        }
        self.index = self
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id.clone(), i))
            .collect();
        self.links = links
            .iter()
            .filter_map(|l| {
                Some(Link {
                    from: *self.index.get(&l.from)?,
                    to: *self.index.get(&l.to)?,
                    distance: l.distance,
                    strength: l.strength,
                    while_dragging: l.while_dragging,
                })
            })
            .collect();
        self.restart(self.alpha.max(0.75));
    }

    /// A start on a ring around the middle, by order.
    fn ring(&self, i: usize, total: usize) -> [f64; 2] {
        let [w, h] = self.size;
        let angle =
            std::f64::consts::TAU * i as f64 / total.max(1) as f64 - std::f64::consts::FRAC_PI_2;
        let spread = w.min(h) * 0.36 * 0.72;
        [
            w / 2.0 + angle.cos() * spread,
            h / 2.0 + angle.sin() * spread,
        ]
    }

    /// Warms the layout to at least `alpha` (0 to 1) so it moves again.
    pub fn restart(&mut self, alpha: f64) {
        self.alpha = self.alpha.max(alpha);
    }

    /// Holds node `id` at `at`, keeping the layout warm while it is held.
    pub fn pin(&mut self, id: &str, at: [f64; 2]) {
        let Some(&i) = self.index.get(id) else {
            return;
        };
        let body = &mut self.bodies[i];
        body.pin = Some(at);
        [body.x, body.y] = at;
        body.vx = 0.0;
        body.vy = 0.0;
        self.alpha = self.alpha.max(self.settings.drag_alpha_floor);
    }

    /// Lets node `id` go where it was held.
    pub fn unpin(&mut self, id: &str) {
        if let Some(&i) = self.index.get(id) {
            self.bodies[i].pin = None;
        }
    }

    fn pinned(&self) -> bool {
        self.bodies.iter().any(|b| b.pin.is_some())
    }

    /// Cooled and nothing held: ticking would not move anything.
    pub fn sleeping(&self) -> bool {
        self.alpha < self.settings.alpha_min && !self.pinned()
    }

    /// The current temperature, 0 when asleep.
    pub fn alpha(&self) -> f64 {
        self.alpha
    }

    /// Node `id`'s position in content points.
    pub fn position(&self, id: &str) -> Option<[f64; 2]> {
        self.index
            .get(id)
            .map(|&i| [self.bodies[i].x, self.bodies[i].y])
    }

    /// Every node's id and position, in the order given.
    pub fn positions(&self) -> impl Iterator<Item = (&str, [f64; 2])> {
        self.bodies.iter().map(|b| (b.id.as_str(), [b.x, b.y]))
    }

    /// Advances one step. Returns whether it is still awake.
    pub fn tick(&mut self) -> bool {
        let s = self.settings;
        let dragging = self.pinned();
        if self.bodies.is_empty() || (self.alpha < s.alpha_min && !dragging) {
            self.alpha = 0.0;
            return false;
        }
        if dragging {
            self.alpha = self.alpha.max(s.drag_alpha_floor);
        }
        self.repel();
        self.pull(dragging);
        if !dragging {
            // A constant pull while dragging would collapse a hand-made
            // arrangement, so it only runs free.
            let [cx, cy] = [self.size[0] / 2.0, self.size[1] / 2.0];
            let k = s.center_strength * self.alpha;
            for b in &mut self.bodies {
                b.vx += (cx - b.x) * k;
                b.vy += (cy - b.y) * k;
            }
        }
        for b in &mut self.bodies {
            if let Some([x, y]) = b.pin {
                (b.x, b.y, b.vx, b.vy) = (x, y, 0.0, 0.0);
                continue;
            }
            b.vx *= s.velocity_decay;
            b.vy *= s.velocity_decay;
            b.x += b.vx;
            b.y += b.vy;
        }
        self.alpha *= 1.0 - s.alpha_decay;
        if self.alpha < s.alpha_min && !dragging {
            self.alpha = 0.0;
            return false;
        }
        true
    }

    /// Repulsion between nodes in the same or neighboring grid cells.
    fn repel(&mut self) {
        let cell = self.settings.cell;
        let key = |b: &Body| ((b.x / cell).floor() as i64, (b.y / cell).floor() as i64);
        let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
        for (i, b) in self.bodies.iter().enumerate() {
            grid.entry(key(b)).or_default().push(i);
        }
        let scale = self.settings.charge * self.alpha;
        for i in 0..self.bodies.len() {
            let (cx, cy) = key(&self.bodies[i]);
            for ox in -1..=1 {
                for oy in -1..=1 {
                    let Some(bucket) = grid.get(&(cx + ox, cy + oy)) else {
                        continue;
                    };
                    for &j in bucket {
                        // Each pair once.
                        if j <= i {
                            continue;
                        }
                        let (a, b) = (&self.bodies[i], &self.bodies[j]);
                        let (mut dx, mut dy) = (b.x - a.x, b.y - a.y);
                        let mut dist2 = dx * dx + dy * dy;
                        if dist2 < 1.0 {
                            (dx, dy, dist2) = (0.5, 0.0, 0.25);
                        }
                        let dist = dist2.sqrt();
                        let soft = dist.max((a.radius + b.radius + 8.0) * 0.55);
                        let force = scale * (a.mass + b.mass) / 2.0 / (soft * soft);
                        let (fx, fy) = (dx / dist * force, dy / dist * force);
                        let (ma, mb) = (a.mass, b.mass);
                        self.bodies[i].vx -= fx / ma;
                        self.bodies[i].vy -= fy / ma;
                        self.bodies[j].vx += fx / mb;
                        self.bodies[j].vy += fy / mb;
                    }
                }
            }
        }
    }

    /// Links pull their ends toward their rest length, each end moving in
    /// inverse proportion to its mass.
    fn pull(&mut self, dragging: bool) {
        for l in &self.links {
            let scale = if dragging { l.while_dragging } else { 1.0 };
            if scale <= 0.0 {
                continue;
            }
            let (from, to) = (&self.bodies[l.from], &self.bodies[l.to]);
            let (mut dx, mut dy) = (to.x - from.x, to.y - from.y);
            let mut dist = dx.hypot(dy);
            if dist < 1e-4 {
                (dx, dy, dist) = (0.01, 0.0, 0.01);
            }
            let bias = (dist - l.distance) / dist * l.strength * scale * self.alpha;
            let (fx, fy) = (dx * bias, dy * bias);
            let (mf, mt) = (from.mass, to.mass);
            let sum = mf + mt;
            self.bodies[l.from].vx += fx * mt / sum;
            self.bodies[l.from].vy += fy * mt / sum;
            self.bodies[l.to].vx -= fx * mf / sum;
            self.bodies[l.to].vy -= fy * mf / sum;
        }
    }
}

/// A start a little way from `parent`, spread by `index`, for a node that
/// belongs near another (a moment beside its session).
pub fn seed_near(parent: [f64; 2], index: usize) -> [f64; 2] {
    let angle = index as f64 * 2.4;
    let reach = 28.0 + (index % 5) as f64 * 6.0;
    [
        parent[0] + angle.cos() * reach,
        parent[1] + angle.sin() * reach,
    ]
}
