use super::{latex_to_typst, layout};

#[test]
fn lays_out_a_formula() {
    let out = layout("x^2", false).unwrap();
    assert!(out.width > 0.0);
    assert_eq!(out.glyphs.len(), 2);
    // The superscript is smaller and raised.
    assert!(out.glyphs[1].size < out.glyphs[0].size);
    assert!(out.glyphs[1].y < out.glyphs[0].y);
}

#[test]
fn baseline_is_inside_the_box() {
    for formula in ["x", "frac(a, b)", "sum_(i=0)^n i", "mat(1, 2; 3, 4)", "a \\ b"] {
        let out = layout(formula, true).unwrap();
        assert!(out.baseline > 0.0 && out.baseline <= out.height, "{formula}");
    }
}

#[test]
fn rejects_what_it_cant_draw() {
    assert!(layout("frac(a", false).is_err());
    assert!(layout("#let x = 1", false).is_err());
    assert!(layout("unknownfunc", false).is_err());
}

#[test]
fn fraction_has_a_rule() {
    let out = layout("frac(a, b)", false).unwrap();
    assert_eq!(out.rects.len(), 1);
    let binom = layout("binom(n, k)", false).unwrap();
    assert!(binom.rects.is_empty());
}

#[test]
fn stretches_delimiters() {
    let small = layout("(x)", true).unwrap();
    let tall = layout("(frac(frac(a, b), frac(c, d)))", true).unwrap();
    assert_ne!(small.glyphs[0].id, tall.glyphs[0].id, "a taller paren is another glyph");
}

#[test]
fn outlines_glyphs() {
    let out = layout("x", false).unwrap();
    let outline = super::glyph_outline(out.glyphs[0].id);
    assert!(!outline.verbs.is_empty());
    assert_eq!(outline.verbs[0], 0, "starts with a move");
}

#[test]
fn uneven_rows_in_delimiters() {
    for formula in ["(a \\ b & c)", "(a & b \\ c)", "abs(\\ a & b & c)"] {
        layout(formula, true).unwrap_or_else(|e| panic!("{formula}: {e}"));
    }
    layout(&typst(r"\left( a \\ b & c \right)"), true).unwrap();
}

#[test]
fn boxes_and_phantoms() {
    assert_eq!(layout("a lt b", true), layout("a < b", true));
    let x = layout("x", true).unwrap();
    let boxed = layout("boxed(x)", true).unwrap();
    assert_eq!(boxed.rects.len(), 4);
    assert!(boxed.width > x.width && boxed.height > x.height);

    let tall = layout("frac(a, b)", true).unwrap();
    let phantom = layout("phantom(frac(a, b))", true).unwrap();
    assert!(phantom.glyphs.is_empty() && phantom.rects.is_empty());
    assert_eq!((phantom.width, phantom.height), (tall.width, tall.height));
    assert_eq!(layout("phantom(x, height: #false)", true).unwrap().height, 0.0);
    assert_eq!(layout("phantom(x, width: #false)", true).unwrap().width, 0.0);
}

/// On a small stack: an overflow aborts, it can't be caught.
#[test]
fn rejects_deep_nesting() {
    let nest = |open: &str, close: &str, n: usize| format!("{}x{}", open.repeat(n), close.repeat(n));
    let check = move || {
        for (open, close) in [
            (r"\frac{1}{", "}"),
            ("{", "}"),
            (r"\hat ", ""),
            ("x^{", "}"),
            (r"\left(", r"\right)"),
            (r"\displaystyle ", ""),
            (r"\sqrt[{", "}]{x}"),
            (r"\begin{matrix}", r"\end{matrix}"),
        ] {
            let latex = nest(open, close, 10);
            layout(&typst(&latex), true).unwrap_or_else(|e| panic!("{latex}: {e}"));
            assert!(latex_to_typst(&nest(open, close, 50_000)).is_err(), "{open}");
        }
        for (open, close) in [
            ("sqrt(", ")"),
            ("(", ")"),
            ("x^(", ")"),
            ("x/", ""),
            ("bold(upright(", "))"),
        ] {
            let formula = nest(open, close, 10);
            layout(&formula, true).unwrap_or_else(|e| panic!("{formula}: {e}"));
            for n in [100, 200, 5000, 50_000] {
                let formula = nest(open, close, n);
                assert!(layout(&formula, true).is_err(), "{open} {n}");
                assert!(super::to_latex(&formula).is_err(), "{open} {n}");
            }
        }
    };
    let thread = std::thread::Builder::new().stack_size(1 << 20).spawn(check).unwrap();
    thread.join().unwrap();
}

fn typst(latex: &str) -> String {
    latex_to_typst(latex).unwrap_or_else(|e| panic!("{latex}: {e}"))
}

#[test]
fn translates_latex() {
    let cases = [
        (r"x^2", "x^(2)"),
        (r"x_{i+1}", "x_(i + 1)"),
        (r"ab", "a b"),
        (r"3.14x", "3.14 x"),
        (r"\frac{a}{b}", "frac(a, b)"),
        (r"\frac12", "frac(1, 2)"),
        (r"\sqrt[3]{x}", "root(3, x)"),
        (r"\alpha + \beta", "α + β"),
        (r"f(x) = -1", r"f \( x \) = − 1"),
        (r"a/b", r"a \/ b"),
        (r"a+b=c", "a + b = c"),
        (r"\sum_{i=1}^n i", "∑_(i = 1)^(n) i"),
        (r"f'(x)", r"f' \( x \)"),
        (r"\left( x \right)", r"lr(\( x \))"),
        (r"\left. x \middle| y \right.", r"lr(x mid(\|) y)"),
        (r"\mathbf{v}", "bold(upright(v))"),
        (r"\text{if } x", r#""if "x"#),
        (r"x \text{ if }", r#"x" if ""#),
        (r"\sin x", "sin x"),
        (r"\operatorname{tr} A", r#"op("tr") A"#),
        (r"\hat{x}", "hat(x)"),
        (r"\not\in", "∉"),
        (r"a \lt b \gt c", "a < b > c"),
        (r"\boxed{x}", "boxed(display(x))"),
        (r"\phantom{x}", "phantom(x)"),
        (r"\hphantom{x}", "phantom(x, height: #false)"),
        (r"\vphantom{x}", "phantom(x, width: #false)"),
        (r"a \, b", "a thin b"),
        (
            r"\begin{pmatrix} 1 & 2 \\ 3 & 4 \end{pmatrix}",
            r#"mat(delim: "(", 1, 2; 3, 4)"#,
        ),
        (
            r"\begin{cases} 1 & x > 0 \\ 0 & \text{else} \end{cases}",
            r#"cases(1 & quad x > 0, 0 & quad "else")"#,
        ),
        (r"{a+b}^2", r#"class("normal", a + b)^(2)"#),
        (r"\int\limits_0^1", "limits(∫)_(0)^(1)"),
        (r"\overbrace{a+b}^{n}", "overbrace(a + b, n)"),
        (
            r"\bigl( x \bigr)",
            r#"class("opening", stretch(\(, size: #1.2em)) x class("closing", stretch(\), size: #1.2em))"#,
        ),
    ];
    for (latex, expected) in cases {
        assert_eq!(typst(latex), expected, "{latex}");
    }
}

#[test]
fn translated_latex_lays_out() {
    let formulas = [
        r"\frac{-b \pm \sqrt{b^2 - 4ac}}{2a}",
        r"\sum_{n=1}^\infty \frac{1}{n^2} = \frac{\pi^2}{6}",
        r"\int_0^1 x^2 \, dx",
        r"\lim_{x \to 0} \frac{\sin x}{x} = 1",
        r"\left\{ x \in \mathbb{R} \;\middle|\; x > 0 \right\}",
        r"\begin{aligned} a &= b + c \\ &= d \end{aligned}",
        r"\begin{bmatrix} a & b \\ c & d \end{bmatrix}",
        r"\begin{array}{c|c} 1 & 2 \\ \hline 3 & 4 \end{array}",
        r"\vec{v} \cdot \hat{n} = \|v\| \cos\theta",
        r"\binom{n}{k} = \frac{n!}{k!(n-k)!}",
        r"\mathcal{L}\{f\}(s) = \int_0^\infty e^{-st} f(t)\,dt",
        r"a \equiv b \pmod{n}",
        r"\underbrace{1 + \cdots + 1}_{n}",
        r"x \xrightarrow{f} y",
        r"\displaystyle\sum_i x_i",
        r"\text{rate} = \frac{\Delta y}{\Delta x}",
        r"\Big( \frac{a}{b} \Big)",
        r"\overline{z} \neq \cancel{z}",
        r"\color{red}{x} + \textcolor{blue}{y}",
        r"\mathrm{d}x \, \mathbb{E}[X]",
        r"\{1, 2\}",
        r"x^{y^z}",
        r"{}^{14}C",
        r"\sqrt{\frac{a}{b}}",
    ];
    for latex in formulas {
        let typst = typst(latex);
        layout(&typst, true).unwrap_or_else(|e| panic!("{latex} -> {typst}: {e}"));
    }
}

#[test]
fn rejects_unsupported_latex() {
    for latex in [
        r"\unknowncommand",
        r"\frac{a}",
        r"\left( x",
        r"\begin{tikzpicture}\end{tikzpicture}",
        r"x^1^2",
    ] {
        assert!(latex_to_typst(latex).is_err(), "{latex}");
    }
}
