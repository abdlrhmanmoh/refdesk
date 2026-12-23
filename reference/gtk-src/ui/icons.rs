//! Small, theme-independent glyphs for the native GTK controls.
use super::*;
use crate::render::{dot, ink, line, round};
use Tool::*;
use cairo::Context;

fn canvas() -> gtk::DrawingArea {
    gtk::DrawingArea::builder()
        .content_width(24)
        .content_height(24)
        .build()
}
pub fn custom_color(color: String) -> gtk::DrawingArea {
    let g = canvas();
    g.set_draw_func(move |_, c, w, h| {
        let (x, y) = ((w / 2) as f64, (h / 2) as f64);
        if !COLORS.contains(&color.as_str()) {
            round(c, [x - 10., y - 10., 20., 20.], 5.);
            ink(c, "#f1efe9");
            c.set_line_width(1.5);
            let _ = c.stroke();
        }
        render::fill(c, [x - 8., y - 8., 16., 16.], 3., &color);
        let contrast = render::note_ink(&color);
        line(c, &[[x - 4., y], [x + 4., y]], 2., contrast);
        line(c, &[[x, y - 4.], [x, y + 4.]], 2., contrast);
    });
    g
}
pub fn glyph(a: Action) -> gtk::DrawingArea {
    let g = canvas();
    g.set_draw_func(move |widget, c, w, h| {
        c.set_line_join(cairo::LineJoin::Round);
        c.set_line_cap(cairo::LineCap::Round);
        let p = [(w / 2) as f64, (h / 2) as f64];
        let active = widget.parent().is_some_and(|b| b.has_css_class("chosen"));
        match a {
            Color(i) => {
                if active {
                    c.arc(p[0], p[1], 10., 0., std::f64::consts::TAU);
                    ink(c, "#f1efe9");
                    c.set_line_width(1.5);
                    let _ = c.stroke();
                }
                dot(c, p, 7.5, COLORS[i])
            }
            _ => icon(c, a, p, if active { CORAL } else { "#dadbdc" }),
        }
    });
    g
}
fn icon(c: &Context, a: Action, [x, y]: Pt, col: &str) {
    let _ = c.save();
    c.translate(x, y);
    c.scale(0.92, 0.92);
    c.translate(-12., -12.);
    let l = |p: &[Pt]| line(c, p, 1.8, col);
    let frame = |r: Rect, k: f64| {
        round(c, r, k);
        ink(c, col);
        c.set_line_width(1.8);
        let _ = c.stroke();
    };
    match a {
        Pick(Select) => l(&[[5., 3.], [20., 12.], [13., 13.], [10., 20.], [5., 3.]]),
        Pick(Pan) => l(&[
            [7., 13.],
            [7., 6.],
            [8.5, 5.],
            [10., 6.],
            [10., 11.],
            [10., 3.5],
            [11.5, 2.5],
            [13., 3.5],
            [13., 11.],
            [13., 5.],
            [14.5, 4.],
            [16., 5.],
            [16., 12.],
            [16., 8.],
            [17.5, 7.],
            [19., 8.],
            [19., 16.],
            [16., 21.],
            [10., 21.],
            [3., 13.],
            [4., 11.],
            [7., 14.],
        ]),
        Pick(Pen) => {
            l(&[
                [4., 20.],
                [5., 15.],
                [16., 4.],
                [18., 4.],
                [20., 6.],
                [20., 8.],
                [9., 19.],
                [4., 20.],
            ]);
            l(&[[14., 6.], [18., 10.]])
        }
        Pick(Arrow) => {
            l(&[[5., 19.], [19., 5.]]);
            l(&[[9., 5.], [19., 5.], [19., 15.]])
        }
        Pick(BoxTool) => frame([4., 5., 16., 14.], 2.),
        Pick(Note) => {
            l(&[
                [4., 4.],
                [20., 4.],
                [20., 14.],
                [14., 20.],
                [4., 20.],
                [4., 4.],
            ]);
            l(&[[14., 20.], [14., 14.], [20., 14.]]);
            l(&[[8., 9.], [15., 9.]])
        }
        Pick(Eraser) => {
            l(&[
                [3., 13.],
                [12., 4.],
                [14., 4.],
                [20., 10.],
                [20., 12.],
                [12., 20.],
                [8., 20.],
                [3., 15.],
                [3., 13.],
            ]);
            l(&[[7., 9.], [15., 17.]]);
            l(&[[12., 20.], [21., 20.]])
        }
        Pick(Picker) => {
            l(&[
                [12., 8.],
                [4., 16.],
                [4., 18.],
                [3., 21.],
                [6., 20.],
                [8., 20.],
                [16., 12.],
            ]);
            l(&[[10., 6.], [18., 14.]]);
            c.move_to(12., 8.);
            c.line_to(16., 4.);
            c.curve_to(19., 1., 23., 5., 20., 8.);
            c.line_to(16., 12.);
            let _ = c.fill();
        }
        Undo | Redo => {
            if a == Redo {
                c.translate(24., 0.);
                c.scale(-1., 1.)
            }
            l(&[[9., 5.], [4., 10.], [9., 15.]]);
            c.move_to(4., 10.);
            c.curve_to(15., 9., 19., 10., 20., 18.);
            let _ = c.stroke();
        }
        Export => {
            l(&[[4., 15.], [4., 20.], [20., 20.], [20., 15.]]);
            l(&[[12., 3.], [12., 15.]]);
            l(&[[7., 10.], [12., 15.], [17., 10.]])
        }
        Zoom(_) | Import => {
            l(&[[6., 12.], [18., 12.]]);
            if a != Zoom(-1.) {
                l(&[[12., 6.], [12., 18.]])
            }
        }
        Fit => {
            for _ in 0..4 {
                l(&[[4., 9.], [4., 4.], [9., 4.]]);
                c.translate(24., 0.);
                c.rotate(std::f64::consts::FRAC_PI_2);
            }
        }
        Grid => {
            for x in [5., 12., 19.] {
                for y in [5., 12., 19.] {
                    dot(c, [x, y], 1.4, col)
                }
            }
        }
        // Half dark, half light: values without colour.
        Gray => {
            c.arc(12., 12., 8.5, 0., std::f64::consts::TAU);
            ink(c, col);
            c.set_line_width(1.8);
            let _ = c.stroke();
            c.arc(
                12.,
                12.,
                8.5,
                -std::f64::consts::FRAC_PI_2,
                std::f64::consts::FRAC_PI_2,
            );
            c.close_path();
            let _ = c.fill();
        }
        // Two bars against a rule. The vertical ones are the same, transposed.
        Arrange(how) => {
            let transposed = matches!(
                how,
                How::Top | How::CenterY | How::Bottom | How::SpreadY | How::SameHeight
            );
            let bar = |a: Pt, b: Pt, width: f64| {
                let p = |[x, y]: Pt| if transposed { [y, x] } else { [x, y] };
                line(c, &[p(a), p(b)], width, col)
            };
            match how {
                How::SpreadX | How::SpreadY => {
                    bar([4., 4.], [4., 20.], 1.5);
                    bar([20., 4.], [20., 20.], 1.5);
                    bar([12., 8.], [12., 16.], 4.);
                }
                _ => {
                    let (rule, long, short) = match how {
                        How::Left | How::Top => (4., [9., 19.], [9., 14.]),
                        How::Right | How::Bottom => (20., [5., 15.], [10., 15.]),
                        _ => (12., [5., 19.], [8., 16.]),
                    };
                    bar([rule, 3.], [rule, 21.], 1.5);
                    bar([long[0], 8.5], [long[1], 8.5], 4.);
                    bar([short[0], 15.5], [short[1], 15.5], 4.);
                }
            }
        }
        Help => {
            frame([2., 5., 20., 14.], 2.);
            for x in [6., 10., 14., 18.] {
                for y in [9., 12.] {
                    dot(c, [x, y], 0.9, col);
                }
            }
            l(&[[8., 15.5], [16., 15.5]])
        }
        _ => {}
    }
    let _ = c.restore();
}
