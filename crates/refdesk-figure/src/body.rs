//! The body before it has a skin: joints from the hips down the tree, the soft
//! shapes on every bone, and the line each part of the skin follows.
use crate::turn::RAD;
use refdesk_core::Pt3;

/// The bodies to choose from. Boards remember them by [`Build::name`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Build {
    #[default]
    Man,
    Woman,
    Strong,
    Child,
}

/// Proportions against a plain adult.
struct Size {
    wide: f64,
    hip: f64,
    thick: f64,
    head: f64,
    leg: f64,
    her: bool,
}

impl Build {
    pub const ALL: [Build; 4] = [Self::Man, Self::Woman, Self::Strong, Self::Child];

    /// What a board stores in `Model::figure`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Man => "man",
            Self::Woman => "woman",
            Self::Strong => "strong",
            Self::Child => "child",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Man => "Man",
            Self::Woman => "Woman",
            Self::Strong => "Strong",
            Self::Child => "Child",
        }
    }
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.name() == name)
    }

    fn size(self) -> Size {
        let (wide, hip, thick, head, leg) = match self {
            Self::Man => (1.04, 0.93, 1.0, 1.0, 1.02),
            Self::Woman => (0.88, 1.03, 0.87, 0.97, 1.02),
            Self::Strong => (1.22, 1.0, 1.2, 1.02, 1.01),
            Self::Child => (0.76, 0.78, 0.82, 1.12, 0.74),
        };
        Size {
            wide,
            hip,
            thick,
            head,
            leg,
            her: self == Self::Woman,
        }
    }
}

/// In the bone's own space. `k` is how far the shape melts into its neighbours.
#[derive(Clone, Copy)]
pub(crate) enum Shape {
    /// Ellipsoid: centre and radii.
    Ball { c: Pt3, r: Pt3, k: f64 },
    /// Tapered limb from `a` to `b`.
    Limb {
        a: Pt3,
        b: Pt3,
        ra: f64,
        rb: f64,
        k: f64,
    },
}
const fn ball(c: Pt3, r: Pt3, k: f64) -> Shape {
    Shape::Ball { c, r, k }
}
const fn limb(a: Pt3, b: Pt3, ra: f64, rb: f64, k: f64) -> Shape {
    Shape::Limb { a, b, ra, rb, k }
}
fn flip([x, y, z]: Pt3) -> Pt3 {
    [-x, y, z]
}
impl Shape {
    fn mirrored(self) -> Self {
        match self {
            Self::Ball { c, r, k } => ball(flip(c), r, k),
            Self::Limb { a, b, ra, rb, k } => limb(flip(a), flip(b), ra, rb, k),
        }
    }
}
fn pair(s: Shape) -> [Shape; 2] {
    [s, s.mirrored()]
}

/// Where a bone lies while the skin is made: turned about z by the angle whose
/// cosine and sine are `c` and `s`, then moved to `at`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Place {
    turn: f64,
    pub at: Pt3,
    pub c: f64,
    pub s: f64,
}
impl Place {
    /// A point in the bone's space.
    pub fn local(&self, p: Pt3) -> Pt3 {
        let (u, v) = (p[0] - self.at[0], p[1] - self.at[1]);
        [
            u * self.c + v * self.s,
            v * self.c - u * self.s,
            p[2] - self.at[2],
        ]
    }
    /// A point of the bone in the figure's space.
    pub fn world(&self, p: Pt3) -> Pt3 {
        [
            self.at[0] + p[0] * self.c - p[1] * self.s,
            self.at[1] + p[0] * self.s + p[1] * self.c,
            self.at[2] + p[2],
        ]
    }
}

pub(crate) struct Part {
    pub name: String,
    pub parent: Option<usize>,
    /// Offset from the parent.
    pub at: Pt3,
    pub shapes: Vec<Shape>,
    /// From, to and radius: skin close to this line follows this joint.
    pub line: (Pt3, Pt3, f64),
    pub tip: Option<Pt3>,
    /// Height of the sole under the joint.
    pub floor: Option<f64>,
    /// The joint whose angles this one repeats.
    pub copy: Option<String>,
    /// The joint this one turns half as far as, which keeps bends round.
    pub half_of: Option<String>,
    pub place: Place,
}

/// A joint as written down below, before it is put in the list.
struct Plan {
    name: &'static str,
    up: &'static str,
    at: Pt3,
    shapes: Vec<Shape>,
    line: (Pt3, Pt3, f64),
    tip: Option<Pt3>,
    floor: Option<f64>,
    /// Degrees the limb is held out while the skin is made.
    bind: f64,
    /// Radius of the helper joint that goes with this one.
    half: Option<f64>,
    copy: Option<&'static str>,
}
impl Plan {
    fn new(
        name: &'static str,
        up: &'static str,
        at: Pt3,
        line: (Pt3, Pt3, f64),
        shapes: Vec<Shape>,
    ) -> Self {
        Plan {
            name,
            up,
            at,
            shapes,
            line,
            tip: None,
            floor: None,
            bind: 0.0,
            half: None,
            copy: None,
        }
    }
}

#[derive(Default)]
struct List {
    parts: Vec<Part>,
}
impl List {
    fn find(&self, name: &str) -> usize {
        self.parts
            .iter()
            .position(|p| p.name == name)
            .expect("parents are listed first")
    }

    /// Adds a joint under `up`. The skin is made with the arms and legs a
    /// little apart, so that they never melt into the body.
    fn push(
        &mut self,
        name: String,
        up: Option<String>,
        at: Pt3,
        bind: f64,
        plan: (Vec<Shape>, (Pt3, Pt3, f64)),
    ) {
        let parent = up.map(|u| self.find(&u));
        let under = parent.map(|p| self.parts[p].place);
        let turn = under.map_or(0.0, |p| p.turn) + bind * RAD;
        let place = Place {
            turn,
            at: match under {
                Some(p) => [
                    p.at[0] + at[0] * p.c - at[1] * p.s,
                    p.at[1] + at[0] * p.s + at[1] * p.c,
                    p.at[2] + at[2],
                ],
                None => at,
            },
            c: libm::cos(turn),
            s: libm::sin(turn),
        };
        self.parts.push(Part {
            name,
            parent,
            at,
            shapes: plan.0,
            line: plan.1,
            tip: None,
            floor: None,
            copy: None,
            half_of: None,
            place,
        });
    }

    fn middle(&mut self, p: Plan) {
        let up = (!p.up.is_empty()).then(|| p.up.to_string());
        self.push(p.name.into(), up, p.at, 0.0, (p.shapes, p.line));
        self.parts.last_mut().expect("just added").tip = p.tip;
    }

    /// Adds the left or right one of a pair; they are written down as the left.
    fn side(&mut self, side: char, mut p: Plan) {
        let k = if side == 'L' { 1.0 } else { -1.0 };
        if side == 'R' {
            p.shapes = p.shapes.into_iter().map(Shape::mirrored).collect();
            p.line = (flip(p.line.0), flip(p.line.1), p.line.2);
        }
        p.at[0] *= k;
        let bind = p.bind * k;
        let name = format!("{}{side}", p.name);
        let up = if p.up == "chest" || p.up == "hips" {
            p.up.to_string()
        } else {
            format!("{}{side}", p.up)
        };
        if let Some(radius) = p.half {
            let line = ([0.0; 3], [0.0, -0.001, 0.0], radius);
            let half = format!("{name} half");
            self.push(half, Some(up.clone()), p.at, bind / 2.0, (vec![], line));
            self.parts.last_mut().expect("just added").half_of = Some(name.clone());
        }
        self.push(name, Some(up), p.at, bind, (p.shapes, p.line));
        let added = self.parts.last_mut().expect("just added");
        added.tip = p.tip;
        added.floor = p.floor;
        added.copy = p.copy.map(|c| format!("{c}{side}"));
    }
}

/// Every joint of a build, parents before their children.
pub(crate) fn skeleton(build: Build) -> Vec<Part> {
    let Size {
        wide: w,
        hip: h,
        thick: t,
        head: q,
        leg: l,
        her,
    } = build.size();
    let a = 0.5 + 0.5 * l;
    let (leg, shin, arm, fore) = (0.44 * l, 0.42 * l, 0.28 * a, 0.245 * a);
    let d = libm::pow(t, 0.6);
    let slim = (w + h) / 2.0 * (1.0 - 0.1 * f64::from(u8::from(her)));
    let (arm_x, leg_x, thigh) = (0.163 * w, 0.084 * h, 0.073 * t);
    let mut list = List::default();

    list.middle(Plan::new(
        "hips",
        "",
        [0.0, 0.08 + shin + leg + 0.04, 0.0],
        ([0.0, -0.03, 0.0], [0.0, 0.05, 0.0], 0.115),
        [ball(
            [0.0, 0.012, -0.002],
            [0.121 * h, 0.1, 0.083 * d],
            0.06,
        )]
        .into_iter()
        .chain(pair(ball(
            [0.068 * h, -0.038, -0.026],
            [0.06 * h, 0.076, 0.066 * d],
            0.07,
        )))
        .collect(),
    ));
    list.middle(Plan::new(
        "waist",
        "hips",
        [0.0, 0.09, 0.0],
        ([0.0, 0.02, 0.0], [0.0, 0.12, 0.0], 0.1),
        vec![ball(
            [0.0, 0.055, 0.0],
            [0.11 * slim, 0.17, 0.079 * d],
            0.09,
        )],
    ));
    let mut chest = vec![
        ball([0.0, 0.105, -0.008], [0.13 * w, 0.16, 0.088 * d], 0.08),
        if her {
            ball([0.0, 0.104, 0.034], [0.092 * w, 0.05, 0.054], 0.06)
        } else {
            ball([0.0, 0.138, 0.024], [0.108 * w, 0.066, 0.062 * d], 0.07)
        },
    ];
    chest.extend(pair(limb(
        [0.02, 0.212, -0.012],
        [arm_x * 0.96, 0.196, -0.008],
        0.046 * d,
        0.043 * t,
        0.07,
    )));
    chest.push(limb(
        [0.0, 0.19, -0.012],
        [0.0, 0.232, -0.012],
        0.046 * d,
        0.036 * d,
        0.06,
    ));
    list.middle(Plan::new(
        "chest",
        "waist",
        [0.0, 0.155, 0.0],
        ([0.0, 0.05, 0.0], [0.0, 0.2, 0.0], 0.12),
        chest,
    ));
    list.middle(Plan::new(
        "neck",
        "chest",
        [0.0, 0.268, -0.006],
        ([0.0, 0.012, 0.0], [0.0, 0.05, 0.005], 0.042),
        vec![limb(
            [0.0, -0.03, 0.0],
            [0.0, 0.1, 0.008],
            0.042 * d,
            0.0375 * d,
            0.016,
        )],
    ));
    let mut head = Plan::new(
        "head",
        "neck",
        [0.0, 0.06, 0.01],
        ([0.0, 0.06, 0.01], [0.0, 0.14, 0.0], 0.068),
        vec![
            ball(
                [0.0, 0.14 * q, -0.006],
                [0.0705 * q, 0.08 * q, 0.086 * q],
                0.03,
            ),
            ball(
                [0.0, 0.086 * q, 0.02],
                [0.049 * q, 0.064 * q, 0.056 * q],
                0.06,
            ),
        ],
    );
    head.tip = Some([0.0, 0.216 * q, 0.0]);
    list.middle(head);

    for side in ['L', 'R'] {
        let mut p = Plan::new(
            "arm",
            "chest",
            [arm_x, 0.194, -0.006],
            ([0.0, -0.015, 0.0], [0.0, -arm, 0.0], 0.037 * t),
            vec![
                limb([0.0; 3], [0.0, -arm, 0.0], 0.046 * t, 0.031 * t, 0.045),
                ball([0.004, -0.05 * a, 0.0], [0.043 * t, 0.075, 0.046 * t], 0.04),
                ball([0.0, -0.15 * a, 0.003], [0.037 * t, 0.085, 0.04 * t], 0.04),
            ],
        );
        p.bind = 42.0;
        list.side(side, p);

        let mut p = Plan::new(
            "forearm",
            "arm",
            [0.0, -arm, 0.0],
            ([0.0; 3], [0.0, -fore, 0.0], 0.028 * t),
            vec![
                limb([0.0; 3], [0.0, -fore, 0.0], 0.031 * t, 0.019, 0.03),
                ball(
                    [0.0, -0.075 * a, 0.001],
                    [0.0335 * t, 0.082, 0.0345 * t],
                    0.04,
                ),
            ],
        );
        p.half = Some(0.046 * t);
        list.side(side, p);

        let mut p = Plan::new(
            "hand",
            "forearm",
            [0.0, -fore, 0.0],
            ([0.0, -0.01, 0.0], [0.0, -0.075, 0.0], 0.02),
            vec![
                limb([0.0; 3], [0.0, -0.03, 0.0], 0.019, 0.0165, 0.025),
                ball([0.0, -0.056, 0.001], [0.0145, 0.046, 0.034], 0.025),
                limb(
                    [-0.002, -0.03, 0.02],
                    [-0.009, -0.066, 0.041],
                    0.0125,
                    0.0105,
                    0.016,
                ),
                limb(
                    [-0.009, -0.066, 0.041],
                    [-0.012, -0.092, 0.046],
                    0.0105,
                    0.0085,
                    0.01,
                ),
            ],
        );
        p.tip = Some([0.0, -0.17, 0.0]);
        list.side(side, p);

        list.side(
            side,
            Plan::new(
                "fingers",
                "hand",
                [0.0, -0.088, 0.0],
                ([0.0, -0.004, 0.0], [0.0, -0.034, 0.0], 0.015),
                vec![ball([0.0, -0.008, 0.0], [0.0125, 0.046, 0.0315], 0.02)],
            ),
        );
        let mut p = Plan::new(
            "tips",
            "fingers",
            [0.0, -0.04, 0.0],
            ([0.0, -0.004, 0.0], [0.0, -0.03, 0.0], 0.013),
            vec![ball([0.0, -0.008, -0.001], [0.0108, 0.042, 0.0265], 0.02)],
        );
        p.copy = Some("fingers");
        list.side(side, p);

        let mut p = Plan::new(
            "leg",
            "hips",
            [leg_x, -0.04, 0.0],
            ([0.0, -0.02, 0.0], [0.0, -leg, 0.0], 0.058 * t),
            vec![
                limb([0.0; 3], [0.0, -leg, 0.0], thigh, 0.044 * t, 0.06),
                ball([0.0, -0.14 * l, 0.006], [0.066 * t, 0.17, 0.071 * t], 0.05),
            ],
        );
        p.bind = 7.0;
        list.side(side, p);

        let mut p = Plan::new(
            "shin",
            "leg",
            [0.0, -leg, 0.0],
            ([0.0; 3], [0.0, -shin, 0.0], 0.038 * t),
            vec![
                limb([0.0; 3], [0.0, -shin, 0.0], 0.044 * t, 0.0245 * d, 0.04),
                ball(
                    [0.0, -0.13 * l, -0.014],
                    [0.0435 * t, 0.115, 0.043 * t],
                    0.05,
                ),
            ],
        );
        p.half = Some(0.06 * t);
        list.side(side, p);

        let mut p = Plan::new(
            "foot",
            "shin",
            [0.0, -shin, 0.0],
            ([0.0, -0.035, -0.02], [0.0, -0.055, 0.09], 0.028),
            vec![
                limb([0.0; 3], [0.0, -0.045, -0.014], 0.0245 * d, 0.031, 0.03),
                limb(
                    [0.0, -0.046, -0.026],
                    [0.0, -0.057, 0.085],
                    0.031,
                    0.0225,
                    0.035,
                ),
                ball([0.0, -0.058, 0.09], [0.0375, 0.022, 0.05], 0.035),
            ],
        );
        p.tip = Some([0.0, -0.06, 0.13]);
        p.floor = Some(-0.08);
        list.side(side, p);

        let mut p = Plan::new(
            "toes",
            "foot",
            [0.0, -0.062, 0.112],
            ([0.0, 0.0, 0.012], [0.0, 0.0, 0.04], 0.02),
            vec![ball([0.0, 0.0, 0.008], [0.0365, 0.018, 0.046], 0.03)],
        );
        p.tip = Some([0.0, -0.005, 0.06]);
        list.side(side, p);
    }
    list.parts
}
