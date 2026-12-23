//! A small landscape print. Drawn at device resolution without external assets.
use super::*;
use crate::render::{dot, fill, ink, label, line};

pub fn draw(c: &cairo::Context, [w, h]: Pt) {
    let _ = c.save();
    c.translate((w / 2.).round(), (h / 2.).round() - 48.);
    let _ = c.save();
    c.rectangle(-133., -60., 266., 120.);
    c.clip();
    fill(c, [-133., -60., 266., 120.], 0., "#30353a");
    dot(c, [48., -19.], 24., CORAL);
    let ridge = |points: &[Pt], color: &str| {
        c.move_to(-135., 60.);
        for &[x, y] in points {
            c.line_to(x, y)
        }
        c.line_to(135., 60.);
        c.close_path();
        ink(c, color);
        let _ = c.fill();
    };
    ridge(
        &[
            [-135., -19.],
            [-113., -28.],
            [-92., -17.],
            [-78., -21.],
            [-30., -2.],
            [1., -13.],
            [26., -3.],
            [56., -12.],
            [70., -10.],
            [109., -30.],
            [135., -21.],
        ],
        "#777d80",
    );
    ridge(
        &[
            [-135., -4.],
            [-94., -14.],
            [-76., -11.],
            [-47., -32.],
            [-22., -10.],
            [-10., -8.],
            [16., 6.],
            [57., 0.],
            [91., -10.],
            [135., -6.],
        ],
        "#535b62",
    );
    ridge(
        &[
            [-135., -20.],
            [-105., -6.],
            [-90., -5.],
            [-50., 8.],
            [0., 14.],
            [58., 6.],
            [75., -1.],
            [91., -2.],
            [135., -19.],
        ],
        "#353e44",
    );
    fill(c, [-134., 14., 268., 48.], 0., "#868989");
    // Sunlight breaking up across the lake.
    for i in 0..33 {
        let y = 15. + i as f64 * 1.4;
        let x = 45. + ((i * 19) % 13) as f64 - 6.;
        let r = 6. + ((i * 7) % 19) as f64;
        line(
            c,
            &[[x - r, y], [x + r, y]],
            1.,
            if i % 3 == 1 { "#ffcca5" } else { "#eb9168" },
        );
        let x = ((i * 67) % 240) as f64 - 131.;
        line(c, &[[x, y], [x + 23., y]], 0.8, "#565e63");
    }
    let fg = "#20292d";
    ridge(
        &[
            [-135., -1.],
            [-87., 13.],
            [-65., 21.],
            [-5., 27.],
            [-94., 35.],
            [-68., 40.],
            [-48., 42.],
            [-9., 55.],
            [50., 60.],
            [105., 38.],
            [77., 35.],
            [109., 22.],
            [135., 17.],
        ],
        fg,
    );
    let pine = |x: f64, y: f64, h: f64| {
        for j in 0..6 {
            let t = j as f64 / 6.;
            let a = y - h + h * t * 0.83;
            let r = h * (0.045 + 0.12 * t);
            c.move_to(x, a);
            c.line_to(x - r, a + h * 0.31);
            c.line_to(x + r, a + h * 0.31);
            c.close_path();
        }
        ink(c, fg);
        let _ = c.fill();
    };
    for j in 0..30 {
        let x = -133. + 3.3 * j as f64;
        pine(
            x,
            8. + j as f64 * 0.63,
            (36. - j as f64) * (0.34 + ((j * 17) % 13) as f64 / 16.),
        );
    }
    pine(-95., 23., 62.);
    pine(-82., 25., 44.);
    pine(117., 37., 50.);
    pine(106., 37., 32.);
    let _ = c.restore();
    for x in [-1., 1.] {
        for y in [-1., 1.] {
            line(
                c,
                &[
                    [x * 126., y * 67.5],
                    [x * 140.5, y * 67.5],
                    [x * 140.5, y * 53.],
                ],
                1.,
                "#767b7e",
            );
        }
    }
    label(
        c,
        [0., 109.],
        "Drop images or a board here",
        22.,
        true,
        true,
        "#ecece9",
    );
    label(
        c,
        [0., 141.],
        &platform::keys("Paste with Ctrl+V   or   press P to sketch"),
        14.,
        false,
        true,
        "#b0b3b8",
    );
    let _ = c.restore();
}
