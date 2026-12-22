use super::to_latex;

/// Compares with runs of spaces in `latex` collapsed, as the output has them.
#[track_caller]
fn check(typst: &str, latex: &str) {
    let expected = latex.split(' ').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    assert_eq!(to_latex(typst).unwrap(), expected, "for `{typst}`");
}

#[test]
fn letters_numbers_and_operators() {
    check("x + 1", "x + 1");
    check("2 x - 3.5", "2 x - 3.5");
    check("a != b", r"a \neq b");
    check("a <= b >= c", r"a \leq  b \geq  c");
}

#[test]
fn symbols_and_modifiers() {
    check("alpha + beta", r"\alpha  + \beta");
    check("x in RR", r"x \in  \mathbb{R}");
    check("a -> b", r"a \to  b");
    check("a arrow.r.long b", r"a \longrightarrow  b");
    check("oo", r"\infty");
    check("dots.c", r"\cdots");
}

#[test]
fn fractions_drop_grouping_parentheses() {
    check("a/b", r"\frac {a}{b}");
    check("(a+b)/2", r"\frac {a+b}{2}");
    check("frac(1, x)", r"\frac {1}{x}");
}

#[test]
fn attachments() {
    check("x^2", "x^{2}");
    check("x_(i+1)^n", "x_{i+1}^{n}");
    check("f'(x)", "f'(x)");
    check("sum_(i=1)^n i", r"\sum _{i=1}^{n} i");
    check("lim_(x -> 0) f", r"\lim _{x \to  0} f");
}

#[test]
fn roots() {
    check("sqrt(x)", r"\sqrt{x}");
    check("root(3, x)", r"\sqrt[3]{x}");
}

#[test]
fn delimiters_scale() {
    // Plain brackets around a line's height, so `f(x)` has no gap.
    check("(a + b)", "(a + b)");
    check("{x}", r"\{x\}");
    check("abs(x)", "|x|");
    check("norm(v)", r"\|v\|");
    check("(x <- y)", r"(x \leftarrow y)");
    // Growing ones around tall content, or when `lr` asks.
    check("(a/b)", r"\left(\frac {a}{b}\right)");
    check("abs(1/x)", r"\left|\frac {1}{x}\right|");
    check("[sum_i x_i]", r"\left[\sum _{i} x_{i}\right]");
    check("lr((a))", r"\left(a\right)");
}

#[test]
fn matrices_vectors_and_cases() {
    check("vec(1, 2)", r"\begin{pmatrix}1 \\ 2\end{pmatrix}");
    check("mat(1, 2; 3, 4)", r"\begin{pmatrix}1 & 2 \\ 3 & 4\end{pmatrix}");
    check(
        r#"mat(delim: "[", a, b; c, d)"#,
        r"\begin{bmatrix}a & b \\ c & d\end{bmatrix}",
    );
    check(
        r#"f(x) = cases(1 "if" x > 0, 0 "else")"#,
        r"f(x) = \begin{cases}1 \text{ if } x > 0 \\ 0 \text{ else}\end{cases}",
    );
}

#[test]
fn accents_styles_and_operators() {
    check("hat(x)", r"\hat {x}");
    check("arrow(v)", r"\vec {v}");
    check("bb(R)", r"\mathbb {R}");
    check("cal(A)", r"\mathcal {A}");
    check("sin x + cos(y)", r"\sin x + \cos (y)");
    check(r#"op("rank") A"#, r"\operatorname{rank} A");
}

#[test]
fn text_and_alignment() {
    // A quoted word stands apart from letters, not from `=`.
    check(r#"x "and" y"#, r"x \text{ and } y");
    check(r#""speed" = d/t"#, r"\text{speed} = \frac {d}{t}");
    check(r"a &= b \ &= c", r"\begin{aligned}a & = b \\ & = c\end{aligned}");
    check(r"\$ 5", r"\$ 5");
}

#[test]
fn boxes_and_phantoms() {
    check("boxed(x)", r"\boxed {x}");
    check("phantom(x)", r"\phantom {x}");
    check("phantom(x, height: #false)", r"\hphantom {x}");
    check("phantom(x, width: #false)", r"\vphantom {x}");
}

#[test]
fn integrals() {
    check("integral_0^1 x dif x", r"\int _{0}^{1} x \mathrm{d} x");
}

#[test]
fn code_and_errors_fail() {
    assert!(to_latex("#x").is_err());
    assert!(to_latex("frac(").is_err());
}
