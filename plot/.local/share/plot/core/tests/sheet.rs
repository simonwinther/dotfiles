//! What lines mean, from typed text to values and pictures.
use plot_core::{
    mesh::{Space, body},
    program::Machine,
    sheet::{self, Kind, Line, Object},
    write,
};

const RANGES: [(f64, f64); 3] = [(-10.0, 10.0), (-6.0, 6.0), (-5.0, 5.0)];

fn lines(texts: &[&str]) -> Vec<Line> {
    let texts: Vec<String> = texts.iter().map(|t| (*t).to_owned()).collect();
    sheet::evaluate(&texts, RANGES, false)
}
fn last(texts: &[&str]) -> Line {
    let line = lines(texts).pop().unwrap();
    assert_eq!(line.problem, None, "{texts:?}");
    line
}
fn number(texts: &[&str]) -> f64 {
    last(texts)
        .number
        .unwrap_or_else(|| panic!("{texts:?} is not a number"))
}
fn shown(texts: &[&str]) -> String {
    last(texts)
        .shown
        .map(|e| write::plain(&e))
        .unwrap_or_default()
}
fn problem(texts: &[&str]) -> String {
    lines(texts)
        .pop()
        .unwrap()
        .problem
        .unwrap_or_else(|| panic!("{texts:?} has no problem"))
        .message
}
/// The height of a drawn function.
fn height(texts: &[&str], x: f64) -> f64 {
    match &last(texts).objects[..] {
        [Object::Function { f, .. }, ..] => Machine::new(f.clone()).at(&[x]),
        other => panic!("{texts:?} draws {other:?}"),
    }
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9 * b.abs().max(1.0), "{a} is not {b}");
}

#[test]
fn python_and_numpy_formulas_keep_their_meaning() {
    for (text, value) in [
        ("-2^2", -4.0),
        ("2**3**2", 512.0),
        ("2^-2", 0.25),
        ("1+2*3", 7.0),
        ("(-2)^2", 4.0),
        ("-5%3", 1.0),
        ("5%-3", -1.0),
        ("-5//3", -2.0),
        ("round(2.5)", 2.0),
        ("round(3.5)", 4.0),
        ("round(1.23456, 2)", 1.23),
        ("sign(0)", 0.0),
        ("mod(-5,3)", 1.0),
        ("1e3+2E-2", 1000.02),
        ("2e", 2.0 * std::f64::consts::E),
        ("5!", 120.0),
        ("50%", 0.5),
        ("sin(90°)", 1.0),
        ("log(2, 8)", 3.0),
        ("log_2(8)", 3.0),
        ("(x>0)*3 + 1 - 3*(x>0)", 1.0),
    ] {
        if text.contains('x') {
            close(height(&[text], 2.0), value);
        } else {
            close(number(&[text]), value);
        }
    }
    close(height(&["y = 2x + sin(pi/2) + e^0"], 3.0), 8.0);
    close(height(&["np.clip(x,-1,1)"], 2.0), 1.0);
    close(height(&["where(x>=0,sqrt(x),0)"], -2.0), 0.0);
    close(height(&["minimum(x,2)+hypot(3,4)"], 4.0), 7.0);
    assert!(height(&["sqrt(x)"], -1.0).is_nan());
    assert!(height(&["1/x"], 0.0).is_infinite());
}

#[test]
fn each_kind_of_line_is_recognized() {
    for (text, kind) in [
        ("", Kind::Empty),
        ("# Homework", Kind::Note),
        ("a = 2", Kind::Number),
        ("x^2", Kind::Function),
        ("y = 2x + 1", Kind::Function),
        ("t^2", Kind::Function),
        ("x = 3", Kind::Equation),
        ("x^2 + y^2 = 4", Kind::Equation),
        ("y > x^2", Kind::Region),
        ("1 < x < 2", Kind::Region),
        ("(cos t, sin t)", Kind::Curve),
        ("r = 1 + cos θ", Kind::Curve),
        ("r^2 = 4cos(2θ)", Kind::Equation),
        ("(1, 2)", Kind::Point),
        ("v = (1, 2)", Kind::Vector),
        ("[1, 2]", Kind::Vector),
        ("[1; 2]", Kind::Vector),
        ("[1 2; 3 4]", Kind::Matrix),
        ("[-y, x]", Kind::Field),
        ("x y", Kind::Surface),
        ("z = x^2 - y^2", Kind::Surface),
        ("x + y + z = 1", Kind::Surface),
        ("x^2 + y^2 + z^2 = 4", Kind::Surface),
        ("(cos(u) cos(v), sin(u) cos(v), sin(v))", Kind::Surface),
        ("{(1, 2), (3, 4)}", Kind::List),
        ("angle([1, 0], [1, 1])", Kind::Angle),
        ("slopefield(x - y)", Kind::Field),
        ("y' = x - y", Kind::Field),
        ("dy/dx = -x/y", Kind::Field),
        ("xy = 1", Kind::Equation),
        ("{x + y = 3, x - y = 1}", Kind::List),
        ("{{1, 2}, {3, 4}}", Kind::Matrix),
    ] {
        let line = last(&[text]);
        assert_eq!(line.kind, kind, "{text}");
    }
    assert!(matches!(
        last(&["x^2 + y^2 + z^2 = 4"]).objects[..],
        [Object::Solid(_)]
    ));
    assert!(matches!(
        last(&["x = 3"]).objects[..],
        [Object::Function { sideways: true, .. }]
    ));
    assert!(matches!(
        last(&["x + y = 1"]).objects[..],
        [Object::Function {
            sideways: false,
            ..
        }]
    ));
}

#[test]
fn lines_use_each_other_in_any_order() {
    close(number(&["f(x) = a x^2", "a = 3", "f(2)"]), 12.0);
    close(
        number(&["f(2)", "g(x) = x + 1", "f(x) = g(x)^2", "f(2)"]),
        9.0,
    );
    close(number(&["g = x^2 + 1", "g(3)"]), 10.0);
    close(number(&["h(x, y) = x - y", "A = (5, 3)", "h(A)"]), 2.0);
    close(height(&["f(x) = x^2", "f(x + 1) - f(x)"], 3.0), 7.0);
    assert_eq!(problem(&["a = b", "b = a"]), "a depends on itself");
    assert_eq!(problem(&["a = 1", "a = 2"]), "a is already defined above");
    assert_eq!(problem(&["f(x) = foo + 1"]), "Unknown name foo");
    close(number(&["f(n) = if(n < 1, 1, n f(n - 1))", "f(6)"]), 720.0);
    assert!(problem(&["f(n) = f(n - 1)", "f(2)"]).contains("without end"));
}

#[test]
fn unknown_letters_become_sliders() {
    let line = last(&["a sin(b x)"]);
    assert_eq!(line.missing, ["a = 1", "b = 1"]);
    assert_eq!(last(&["sin(x - t)"]).missing, ["t = 1"]);
    assert!(last(&["a = 2", "a x"]).missing.is_empty());
    assert!(last(&["k = -1.5"]).slider);
    assert!(!last(&["k = 1 + 1"]).slider);
    let lines = lines(&["f(x) = a x", "f(2)"]);
    assert!(lines.iter().all(|l| l.missing == ["a = 1"]));
}

#[test]
fn vectors_and_matrices_calculate() {
    let m = "A = [1, 2; 3, 4]";
    assert_eq!(shown(&[m, "A [5, 6]"]), "[17; 39]");
    assert_eq!(shown(&[m, "A^-1"]), "[-2, 1; 1.5, -0.5]");
    assert_eq!(shown(&[m, "A^T"]), "[1, 3; 2, 4]");
    assert_eq!(shown(&[m, "A'"]), "[1, 3; 2, 4]");
    assert_eq!(shown(&[m, "A^2 - 5A"]), "[2, 0; 0, 2]");
    assert_eq!(shown(&["[[1, 2], [3, 4]] + identity(2)"]), "[2, 2; 3, 5]");
    assert_eq!(
        shown(&["u = [1, 0]", "v = [2, 3]", "[u v]"]),
        "[1, 2; 0, 3]"
    );
    close(number(&[m, "det(A)"]), -2.0);
    close(number(&[m, "|A|"]), -2.0);
    close(number(&["u = [3, 4]", "|u|"]), 5.0);
    close(number(&["u = [3, 4]", "u · [1, 2]"]), 11.0);
    assert_eq!(shown(&["[1, 0, 0] × [0, 1, 0]"]), "[0; 0; 1]");
    assert_eq!(shown(&["(1, 2) + [3, 1]"]), "(4, 3)");
    assert_eq!(shown(&["(4, 3) - (1, 2)"]), "[3; 1]");
    assert_eq!(shown(&["2[1, 2]"]), "[2; 4]");
    assert_eq!(shown(&["eigenvalues([2, 1; 1, 2])"]), "{3, 1}");
    assert_eq!(shown(&["eigenvectors([2, 0; 1, 3])"]), "{[0; 1], [-1; 1]}");
    assert_eq!(shown(&["rref([1, 2, 3; 4, 5, 6])"]), "[1, 0, -1; 0, 1, 2]");
    assert_eq!(shown(&["[2, 1; 1, 3] \\ [3, 5]"]), "[0.8; 1.4]");
    assert_eq!(
        problem(&[m, "A [1, 2, 3]"]),
        "A 2 × 2 matrix cannot be multiplied by a vector with 3 entries"
    );
    assert_eq!(
        problem(&["[1, 2] + 3"]),
        "A vector with 2 entries cannot be added to a number"
    );
    assert_eq!(
        problem(&["inv([1, 2; 2, 4])"]),
        "This matrix has no inverse, since its determinant is 0"
    );
    // A matrix acts on the coordinates of a field or curve as well.
    assert_eq!(last(&["[0, -1; 1, 0] [x, y]"]).kind, Kind::Field);
    assert_eq!(last(&["[2, 0; 0, 1] (cos t, sin t)"]).kind, Kind::Curve);
    close(number(&["u = [1, 2]", "v = [3, 4]", "u^T v"]), 11.0);
    assert_eq!(
        shown(&["u = [1, 2]", "v = [3, 4]", "u v^T"]),
        "[3, 4; 6, 8]"
    );
}

#[test]
fn derivatives_are_written_the_way_people_write_them() {
    for (f, slope) in [
        ("x^3 - 2x", "3x^2 - 2"),
        ("sin(x)", "cos(x)"),
        ("sin(x^2)", "2x * cos(x^2)"),
        ("e^(2x)", "2e^(2x)"),
        ("x sin(x)", "x * cos(x) + sin(x)"),
        ("x^2 e^x", "x^2 * e^x + 2x * e^x"),
        ("sin(x) cos(x)", "cos(x)^2 - sin(x)^2"),
        ("x/(x^2 + 1)", ""),
        ("ln(x)", "1 / x"),
        ("x e^x", "x * e^x + e^x"),
        ("1/x", "-1 / x^2"),
        ("sqrt(x)", "1 / (2sqrt(x))"),
        ("cos(3x)", "-3sin(3x)"),
        ("x^x", ""),
    ] {
        let line = &format!("f(x) = {f}");
        if !slope.is_empty() {
            assert_eq!(shown(&[line, "f'(x)"]), slope, "{f}");
        }
        // Compare with a difference quotient as well.
        let at = 0.7;
        let h = 1e-6;
        let quotient = (height(&[line], at + h) - height(&[line], at - h)) / (2.0 * h);
        let found = height(&[line, "f'(x)"], at);
        assert!(
            (found - quotient).abs() < 1e-6,
            "{f}: {found} is not {quotient}"
        );
    }
    close(number(&["f(x) = x^4", "f''(2)"]), 48.0);
    close(number(&["f(x) = 5", "f'(x)"]), 0.0);
    assert_eq!(number(&["sin(π) + cos(π/2) + tan(π)"]), 0.0);
    assert!(number(&["tan(π/2)"]).is_nan());
    assert_eq!(shown(&["d/dx (x^2)"]), "2x");
    assert_eq!(shown(&["taylor(cos(x), 0, 4)"]), "1 - x^2 / 2 + x^4 / 24");
    assert_eq!(shown(&["taylor(sin(x), π/2, 3)"]), "1 - (x - π / 2)^2 / 2");
    // The curve passes through the gap at 0.
    assert_eq!(
        shown(&["taylor(sin(x)/x, 0, 4)"]),
        "1 - x^2 / 6 + x^4 / 120"
    );
    assert_eq!(
        shown(&["taylor(x^2 + (1 - cos(x))/x^2, 0, 2)"]),
        "0.5 + 23x^2 / 24"
    );
    assert_eq!(shown(&["tangent(sin(x)/x, 0)"]), "1");
    for text in [
        "taylor(1/x, 0, 2)",
        "tangent(ln(x), 0)",
        "tangent(sqrt(x), 0)",
    ] {
        assert_eq!(problem(&[text]), "The function has no finite slope there");
    }
    assert_eq!(
        shown(&["f(x) = x/(x^2 + 1)", "f''(x)"]),
        "-2x * (3 - x^2) / (x^2 + 1)^3"
    );
    assert_eq!(shown(&["det([x, 1; 2, x])"]), "x^2 - 2");
    assert_eq!(shown(&["diff(x^2/(x - 1), x, 2)"]), "2 / (x - 1)^3");
    assert_eq!(
        shown(&["f(x) = x/(x^2 + 1)", "f'''(x)"]),
        "-6(x^4 - 6x^2 + 1) / (x^2 + 1)^4"
    );
    assert_eq!(shown(&["grad(x^2 + 3y)"]), "[2x; 3]");
    assert_eq!(shown(&["curl([-y, x])"]), "2");
    assert_eq!(shown(&["jacobian([x y, x + y])"]), "[y, x; 1, 1]");
}

#[test]
fn every_function_agrees_with_its_derivative() {
    for f in [
        "tan(x)",
        "asin(x)",
        "acos(x)",
        "atan(x)",
        "sinh(x)",
        "cosh(x)",
        "tanh(x)",
        "asinh(x)",
        "acosh(x + 1)",
        "atanh(x)",
        "log2(x)",
        "log10(x)",
        "cbrt(x)",
        "abs(x - 1)",
        "gamma(x + 1)",
        "lngamma(x)",
        "erf(x)",
        "sigmoid(x)",
        "softplus(x)",
        "gelu(x)",
        "sinc(x)",
        "relu(x)",
        "normal(x, 1, 2)",
        "normalcdf(x)",
        "max(x, x^2)",
        "min(x, x^2)",
        "mod(x, 0.4)",
        "hypot(x, 2)",
        "atan2(x, 2)",
        "2^x",
        "x^sin(x)",
        "if(x < 1, x^2, x)",
        "sum(x^k / k, k, 1, 30)",
        "integral(sin(t x), t, 0, 1)",
        "product(x + k, k, 1, 3)",
        "clamp(x, 0, 1)",
    ] {
        for at in [0.31, 0.73] {
            let h = 1e-5;
            let quotient = (height(&[f], at + h) - height(&[f], at - h)) / (2.0 * h);
            let found = match last(&[&format!("diff({f})")]) {
                line if line.number.is_some() => line.number.unwrap(),
                _ => height(&[&format!("diff({f})")], at),
            };
            assert!(
                (found - quotient).abs() < 1e-5 * quotient.abs().max(1.0),
                "{f} at {at}: {found} is not {quotient}"
            );
        }
    }
}

#[test]
fn two_curves_enclose_an_area_that_never_cancels_out() {
    let sheet = |last: &'static str| ["f(x) = x^2", "g(x) = x + 2", last];
    for (area, value) in [
        ("area(f, g)", 4.5),
        ("area(g, f)", 4.5),
        ("area(f, g, 0, 3)", 10.0 / 3.0 + 11.0 / 6.0),
        ("area(f, g, 3, 0)", 10.0 / 3.0 + 11.0 / 6.0),
        ("area(y = x^3, y = x)", 0.5),
        ("area(f, 4)", 32.0 / 3.0),
    ] {
        close(number(&sheet(area)), value);
    }
    match &last(&sheet("area(f, g)")).objects[..] {
        [Object::Area { from, to, .. }] => assert_eq!((*from, *to), (-1.0, 2.0)),
        other => panic!("{other:?}"),
    }
    assert!(problem(&["area(x^2, -1)"]).contains("area(f, g, a, b)"));
    assert!(problem(&["area(x^2)"]).starts_with("Write area(f, g)"));
}

#[test]
fn the_value_of_a_function_is_the_height_of_its_graph() {
    let known = ["g(x) = x^2 + 1", "d = {(0, 1), (1, 3), (2, 6)}", "a = 2"];
    for body in [
        "x^2 - a",
        "diff(x^3)",
        "diff(x^3, x) + x",
        "diff(sin(x), x, 2)",
        "diff(g)",
        "g",
        "g + x",
        "g'",
        "a g'(x)",
        "integral(x^2)",
        "integral(x^2, 0, x)",
        "integral(t^2, 0, x)",
        "integral(x^2, 0, 1)",
        "taylor(sin(x), 0, 3)",
        "taylor(g, 1, 1)",
        "tangent(x^2, 1)",
        "tangent(g, a)",
        "limit(sin(x)/x, 0) x",
        "fit(d, 1)",
        "sum(x^k, k, 0, 3)",
        "area(x^2, x) + x",
    ] {
        let definition = format!("f(x) = {body}");
        let with = |last: &str| {
            let texts = known.iter().copied().chain([definition.as_str(), last]);
            let texts: Vec<_> = texts.map(str::to_owned).collect();
            let mut lines = sheet::evaluate(&texts, RANGES, false);
            let line = lines.pop().unwrap();
            assert_eq!(line.problem, None, "{body}");
            (lines.pop().unwrap(), line)
        };
        let at = |line: &Line, x: f64| match line.objects.last() {
            Some(Object::Function { f, .. }) => Machine::new(f.clone()).at(&[x]),
            other => panic!("{body}: {other:?}"),
        };
        let graph = with("").0;
        for x in [1.5, -0.5] {
            let value = with(&format!("f({x})")).1.number;
            let value = value.unwrap_or_else(|| panic!("f({x}) is not a number for {body}"));
            assert!((value - at(&graph, x)).abs() < 1e-7, "{body}: {value}");
            // The argument may contain x itself.
            let moved = with("h(x) = f(2x - 1)").1;
            assert!((at(&moved, (x + 1.0) / 2.0) - value).abs() < 1e-7, "{body}");
        }
    }
}

#[test]
fn formulas_from_calculus_take_values() {
    let f = "f(x) = x^3";
    for (text, value) in [
        ("diff(f)(2)", 12.0),
        ("diff(f) (2)", 12.0),
        ("2 diff(f)(2)^2", 288.0),
        ("integral(f)(2)", 4.0),
        ("taylor(f, 1, 1)(3)", 7.0),
        ("tangent(f, 1)(3)", 7.0),
        ("fit({(0, 0), (1, 2)}, 1)(5)", 10.0),
        ("diff(3x)(5)", 3.0),
        // Numbers still multiply.
        ("integral(f, 0, 2)(3)", 12.0),
        ("det([1, 2; 3, 4])(3)", -6.0),
    ] {
        close(number(&[f, text]), value);
    }
    let g = "g(x, y) = 3x + y^2";
    let field = "F(x, y) = (x y, x + y)";
    for (text, result) in [
        ("grad(g)(1, 2)", "[3; 4]"),
        ("grad(g)((1, 2))", "[3; 4]"),
        ("diff(g, y)(1, 5)", "10"),
        ("jacobian(F)(2, 5)", "[5, 2; 1, 1]"),
        ("divergence(F)(2, 5)", "6"),
        ("diff(x^2)(x + 1)", "2(x + 1)"),
        ("[diff(x^2)(1), diff(x^2)(2)]", "[2; 4]"),
    ] {
        assert_eq!(shown(&[g, field, text]), result, "{text}");
    }
    // A function with the same name in the sheet comes first.
    close(number(&["fit(x) = x^2", "fit(2)(3)"]), 12.0);
}

#[test]
fn commands_from_geogebra_work() {
    let sheet = [
        "f(x) = x^3 - 3x",
        "A = [1, 2; 3, 4]",
        "P = (0, 0)",
        "Q = (3, 0)",
        "R = (0, 4)",
    ];
    let with = |last: &'static str| sheet.iter().copied().chain([last]).collect::<Vec<_>>();
    for (text, result) in [
        ("Derivative(f)", "3x^2 - 3"),
        ("Integral(f, 0, 1)", "-1.25"),
        ("Root(f)", "{(-sqrt(3), 0), (0, 0), (sqrt(3), 0)}"),
        ("Root(8, 3)", "2"),
        ("Extremum(f)", "{(-1, 2), (1, -2)}"),
        ("Tangent(2, f)", "9x - 16"),
        ("Tangent((2, 5), f)", "9x - 16"),
        ("Intersect(f, y = x)", "{(-2, -2), (0, 0), (2, 2)}"),
        ("Determinant(A)", "-2"),
        ("Invert(A)", "[-2, 1; 1.5, -0.5]"),
        ("A - 2I", "[-1, 2; 3, 2]"),
        ("Element({4, 5, 6}, 2)", "5"),
        ("Length({4, 5, 6})", "3"),
        ("Length(Q)", "3"),
        ("Vector(R)", "[0; 4]"),
        ("Vector(Q) . Vector(P, (2, 1))", "6"),
        ("Circle(P, Q, R)", "(x - 1.5)^2 + (y - 2)^2 = 6.25"),
        ("Polygon(P, Q, 4)", "9"),
    ] {
        assert_eq!(shown(&with(text)), result, "{text}");
    }
    let curve = |text| last(&[text]).objects;
    assert!(matches!(
        curve("Curve(cos(t), sin(t), t, 0, 9)")[..],
        [Object::Curve { .. }]
    ));
    assert!(matches!(
        curve("Surface(u, v, u v, u, 0, 1, v, 0, 1)")[..],
        [Object::Patch { .. }]
    ));
    // The tangent at a turning point is a level line.
    assert_eq!(last(&with("Tangent(1, f)")).kind, Kind::Function);
    assert_eq!(
        shown(&["A = [2, 1; 1, 2]", "roots(det(A - x I))"]),
        "{(1, 0), (3, 0)}"
    );
    close(
        number(&["p(M) = det(M - I)", "p([3, 0, 0; 0, 3, 0; 0, 0, 2])"]),
        4.0,
    );
    assert!(problem(&["circle((0, 0), (1, 1), (2, 2))"]).contains("one line"));
    assert_eq!(
        last(&["L = [1, 0; 3, 1]", "U = [1, 2; 0, -2]", "LU"]).kind,
        Kind::Matrix
    );
}

#[test]
fn parameters_with_other_names_work_in_calculus() {
    for (sheet, value) in [
        (&["f(s) = diff(s^3)", "f(2)"][..], 12.0),
        (&["f(a, x) = a diff(x^3, x)", "f(2, 3)"], 54.0),
        (&["f(x, y) = diff(x^2 y, x)", "f(2, 3)"], 12.0),
        (&["f(t) = integral(x^2, 0, t)", "f(3)"], 9.0),
        (&["F(s) = integral(e^(-s t), t, 0, ∞)", "F(2)"], 0.5),
        (&["f(n) = sum(k^2, k, 1, n)", "f(5)"], 55.0),
        (&["f(x) = 1 if x < 1 else x f(x - 1)", "f(5)"], 120.0),
        (
            &[
                "H(n, x) = 1 if n < 1 else 2x H(n - 1, x) - diff(H(n - 1, x), x)",
                "H(3, 2)",
            ],
            40.0,
        ),
    ] {
        close(number(sheet), value);
    }
    close(height(&["f(a) = a diff(x^3)", "f(2)"], 1.0), 6.0);
    assert_eq!(shown(&["f(x) = diff(x^2)", "f({1, 2})"]), "{2, 4}");
    let tangent = last(&["T(t) = tangent(x^2, t)", "T(1)"]);
    assert!(matches!(
        tangent.objects[..],
        [Object::Point(_), Object::Function { .. }]
    ));
}

#[test]
fn functions_of_x_and_y_are_surfaces_even_when_they_use_only_one() {
    for (sheet, height) in [
        (&["f(x, y) = x + 4"][..], 6.0),
        (&["f(x, y) = 4"], 4.0),
        (&["f(s, t) = t"], 3.0),
        (&["f(x, y) = x^2 + y^2", "diff(f, x)"], 4.0),
        (&["f(x, y) = x^2 + y^2", "diff(diff(f, y), y)"], 2.0),
    ] {
        let line = last(sheet);
        assert_eq!(line.kind, Kind::Surface, "{sheet:?}");
        let [Object::Surface(f)] = &line.objects[..] else {
            panic!("{sheet:?}: {:?}", line.objects)
        };
        close(Machine::new(f.clone()).at(&[2.0, 3.0]), height);
    }
    let sheet = ["f(x, y) = x^2 y", "f_x = diff(f, x)", "f_x(2, 3)"];
    close(number(&sheet), 12.0);
    for sheet in [&["f(x) = x"][..], &["f(x, y) = x y", "f(x, 1)"], &["y = x"]] {
        assert_eq!(last(sheet).kind, Kind::Function, "{sheet:?}");
    }
    assert_eq!(last(&["f(x, y) = x < 1"]).kind, Kind::Region);
}

#[test]
fn surfaces_meet_in_a_curve_that_lies_on_both() {
    type Gap = fn(f64, f64, f64) -> f64;
    let sphere: Gap = |x, y, z| x * x + y * y + z * z - 9.0;
    let cases: [(&[&str], [Gap; 2]); 8] = [
        (
            &["f(x, y) = x^2 + y^2", "g(x, y) = 4", "intersect(f, g)"],
            [|x, y, z| z - x * x - y * y, |_, _, z| z - 4.0],
        ),
        (
            &["intersect(x^2 + y^2 + z^2 = 9, x + y + z = 1)"],
            [sphere, |x, y, z| x + y + z - 1.0],
        ),
        (
            &["intersect(z = x/2, sphere((0, 0, 0), 3))"],
            [sphere, |x, _, z| z - x / 2.0],
        ),
        (
            &["intersect(plane((0, 0, 1), (1, 1, 1)), x - y + 2z = 0)"],
            [|x, y, z| x + y + z - 1.0, |x, y, z| x - y + 2.0 * z],
        ),
        (
            &["f(x) = x^2", "intersect(z = x + y, f)"],
            [|x, y, z| z - x - y, |x, _, z| z - x * x],
        ),
        (
            &["f(x, y) = x", "g(x, y) = 1 - y", "intersect(f, g)"],
            [|x, _, z| z - x, |_, y, z| z - 1.0 + y],
        ),
        (
            &["intersect(z = x y, x + y = 1)"],
            [|x, y, z| z - x * y, |x, y, _| x + y - 1.0],
        ),
        (
            &["a = 2", "intersect(z = a x, x^2 + y^2 = z^2 + 1)"],
            [|x, _, z| z - 2.0 * x, |x, y, z| x * x + y * y - z * z - 1.0],
        ),
    ];
    let space = Space::default();
    for (sheet, gaps) in cases {
        let line = last(sheet);
        assert_eq!(line.problem, None, "{sheet:?}");
        let curve = body(&line.objects[0], &space, 1.0);
        let places = curve.lines.iter().flat_map(|line| &line.path);
        let places: Vec<_> = places.map(|p| space.unboxed(*p)).collect();
        assert!(places.len() > 20, "{sheet:?}: {}", places.len());
        for [x, y, z] in places {
            let off = gaps.map(|gap| gap(x, y, z).abs());
            // A pixel is 0.01 wide, and the gaps grow a few times faster.
            assert!(off.iter().all(|v| *v < 0.03), "{sheet:?}: {off:?}");
        }
    }
    let two = problem(&["intersect(sphere((0, 0, 0), 3), sphere((1, 0, 0), 3))"]);
    assert!(two.contains("what z is"), "{two}");
    assert!(problem(&["intersect(z = x y, t^2)"]).contains("two surfaces"));
}

#[test]
fn curves_that_only_touch_do_so_in_an_exact_place() {
    for (text, places) in [
        ("intersect(x^2, tangent(x^2, 1))", "{(1, 1)}"),
        ("intersect(e^x, x + 1)", "{(0, 1)}"),
        ("roots(x^2 - 6x + 9)", "{(3, 0)}"),
        ("roots(x^4)", "{(0, 0)}"),
        ("roots((x - 1/3)^4)", "{(1 / 3, 0)}"),
        ("roots(sin(x) - 1, 0, 5)", "{(π / 2, 0)}"),
    ] {
        assert_eq!(shown(&[text]), places, "{text}");
    }
}

#[test]
fn integrals_sums_limits_and_special_points() {
    close(number(&["integral(x^2, 0, 3)"]), 9.0);
    close(number(&["f(x) = sin(x)", "integral(f, 0, π)"]), 2.0);
    close(
        number(&["integral(e^(-x^2), -∞, ∞)"]),
        std::f64::consts::PI.sqrt(),
    );
    close(height(&["integral(2t, t, 0, x)"], 3.0), 9.0);
    for (f, whole) in [
        ("x^2", "x^3 / 3"),
        ("cos(x)", "sin(x)"),
        ("sin(2x)", "-cos(2x) / 2"),
        ("3x^2 - 4x + 1", "x^3 - 2x^2 + x"),
        ("1/x", "ln(|x|)"),
        ("sqrt(x)", ""),
        ("e^(3x)", "e^(3x) / 3"),
        ("x e^x", "x * e^x - e^x"),
        ("x^2 sin(x)", ""),
        ("2^x", ""),
        ("ln(x)", "x * ln(x) - x"),
        ("1/(2x + 1)^2", ""),
        ("e^(-x^2)", ""),
        ("tan(x)", ""),
    ] {
        let line = &format!("integral({f})");
        if !whole.is_empty() {
            assert_eq!(shown(&[line]), whole, "{f}");
        }
        let (at, h) = (0.7, 1e-5);
        let quotient = (height(&[line], at + h) - height(&[line], at - h)) / (2.0 * h);
        assert!(
            (quotient - height(&[f], at)).abs() < 1e-6,
            "{f}: {quotient}"
        );
    }
    close(number(&["sum(k^2, k, 1, 100)"]), 338_350.0);
    close(number(&["sum({1, 2, 3})"]), 6.0);
    close(number(&["product(k, k, 1, 5)"]), 120.0);
    close(number(&["limit(sin(x)/x, 0)"]), 1.0);
    close(number(&["limit((1 + 1/x)^x, ∞)"]), std::f64::consts::E);
    assert!(problem(&["limit(1/x, 0)"]).contains("does not approach"));
    assert_eq!(shown(&["roots(x^2 - 4)"]), "{(-2, 0), (2, 0)}");
    assert_eq!(shown(&["roots((x - 1)^2)"]), "{(1, 0)}");
    assert_eq!(shown(&["roots(1/x)"]), "{}");
    assert_eq!(shown(&["extrema(x^3 - 3x)"]), "{(-1, 2), (1, -2)}");
    assert_eq!(shown(&["extrema(|x|)"]), "{(0, 0)}");
    assert_eq!(shown(&["inflections(x^3)"]), "{(0, 0)}");
    assert_eq!(shown(&["intersect(x^2, x + 2)"]), "{(-1, 1), (2, 4)}");
    assert_eq!(shown(&["tangent(x^2, 1)"]), "2x - 1");
    assert_eq!(shown(&["solve(x^2 = 9)"]), "{-3, 3}");
    assert_eq!(shown(&["roots(sin(x), 0, 7)"]), "{(0, 0), (π, 0), (2π, 0)}");
    close(
        number(&["arclength((cos t, sin t), 0, 2π)"]),
        std::f64::consts::TAU,
    );
}

#[test]
fn shapes_measure_themselves() {
    close(number(&["A = (0, 0)", "B = (3, 4)", "segment(A, B)"]), 5.0);
    close(number(&["polygon((0, 0), (4, 0), (0, 3))"]), 6.0);
    close(number(&["span([2, 0], [1, 3])"]), 6.0);
    close(
        number(&["angle((1, 0), (0, 0), (0, 2))"]),
        std::f64::consts::FRAC_PI_2,
    );
    assert_eq!(last(&["circle((1, 2), 3)"]).kind, Kind::Equation);
    assert_eq!(shown(&["line((0, 1), (1, 3))"]), "y = 2x + 1");
    assert_eq!(
        shown(&["intersect(line((0, 0), (1, 1)), y = 2)"]),
        "{(2, 2)}"
    );
    close(number(&["f(rate) = 2rate", "f(3) + log_2 8"]), 9.0);
}

#[test]
fn data_is_summarized_and_fitted() {
    close(number(&["mean({1, 2, 3, 6})"]), 3.0);
    close(number(&["median({5, 1, 3})"]), 3.0);
    close(number(&["std({2, 4, 4, 4, 5, 5, 7, 9})"]), 2.0);
    assert_eq!(shown(&["fit({(0, 1), (1, 3), (2, 5)})"]), "2x + 1");
    close(
        height(&["fit({(0, 0), (1, 1), (2, 4), (3, 9)}, 2)"], 5.0),
        25.0,
    );
    assert_eq!(shown(&["{1, 2, 3}^2"]), "{1, 4, 9}");
    assert_eq!(last(&["x^{1, 2, 3}"]).objects.len(), 3);
    assert_eq!(shown(&["seq(k^2, k, 1, 4)"]), "{1, 4, 9, 16}");
    assert_eq!(shown(&["1..4"]), "{1, 2, 3, 4}");
}

#[test]
fn restrictions_bound_curves() {
    assert!(height(&["x^2 {0 < x < 2}"], 3.0).is_nan());
    close(height(&["x^2 {0 < x < 2}"], 1.5), 2.25);
    assert!(height(&["y = x^2 {y < 4}"], 3.0).is_nan());
    match last(&["(t, t^2) {0 < t < 3}"]).objects[..] {
        [Object::Curve { from, to, .. }] => assert_eq!((from, to), (0.0, 3.0)),
        ref other => panic!("{other:?}"),
    }
    match last(&["(cos t, sin t)"]).objects[..] {
        [Object::Curve { from, to, .. }] => assert_eq!((from, to), (0.0, std::f64::consts::TAU)),
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn hostile_input_never_panics_or_hangs() {
    let start = std::time::Instant::now();
    for text in [
        "sum(k, k, 1, 10^12)",
        "sum(sum(sum(i j k x, i, 1, 900), j, 1, 900), k, 1, 900)",
        "((((((((((x^x)^x)^x)^x)^x)^x)^x)^x)^x)^x)'",
        "taylor(tan(sin(x^2)/x), 1, 20)",
        "[1, 2; 3, 4]^999",
        "1..10^9",
        "identity(10^6)",
        "f(x) = f(x)",
        "{1, 2} + {1, 2, 3}",
        "eigenvalues([1, x; 2, 3])",
        "1/0",
        "0/0",
        "|",
        "||",
        "[",
        "{",
        "<",
        "''",
        "x'",
        "(1)(2)(3)",
        "f(",
        "[1, 2](3)",
        "det(det(det))",
        "sin",
        "det",
        "∞ - ∞",
        "x[1]",
        "[1, 2][3]",
        "polygon()",
        "integral()",
        "π = 3",
        "if(x)",
        "=",
        "= 2",
        "x =",
        "\u{1F600}",
        "x\u{0301}",
    ] {
        for lenient in [false, true] {
            sheet::evaluate(&[text.to_owned()], RANGES, lenient);
        }
    }
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn several_equations_are_solved_together() {
    assert_eq!(shown(&["solve(x + y = 3, x - y = 1)"]), "(2, 1)");
    assert_eq!(
        shown(&["solve({x + y + z = 6, x - y = 0, z = 3})"]),
        "(1.5, 1.5, 3)"
    );
    assert_eq!(shown(&["solve(a x + y = 3, x = 1)", "a = 2"]), "");
    assert_eq!(shown(&["a = 2", "solve(a x + y = 3, x = 1)"]), "(1, 1)");
    assert_eq!(
        shown(&["solve(x^2 + y^2 = 25, y = x + 1)"]),
        "{(-4, -3), (3, 4)}"
    );
    assert_eq!(
        problem(&["solve(x + y = 3, x + y = 4)"]),
        "These equations contradict each other"
    );
    assert_eq!(
        problem(&["solve(x + y = 3, 2x + 2y = 6)"]),
        "These equations have more than one solution"
    );
}

#[test]
fn sums_within_sums_stay_exact_and_leave_room_for_other_lines() {
    let nested = "sum(sum(j k, j, 1, 900), k, 1, 900)";
    assert_eq!(number(&[nested]), 405_450.0 * 405_450.0);
    assert_eq!(
        number(&[nested, "sum(sum(j + k, j, 1, 700), k, 1, 700)", "2 + 3"]),
        5.0
    );
}

#[test]
fn words_that_may_still_become_a_name_are_unfinished() {
    let unfinished = |text: &str, lenient| {
        let line = sheet::evaluate(&[text.into()], RANGES, lenient)
            .pop()
            .unwrap();
        line.problem
            .unwrap_or_else(|| panic!("{text} has no problem"))
            .unfinished
    };
    for text in ["2x + cros", "lamb", "sin("] {
        assert!(unfinished(text, true), "{text}");
    }
    assert!(!unfinished("cros", false), "nobody is typing");
    for text in ["hello", "cros + 1", "3 $ a"] {
        assert!(!unfinished(text, true), "{text}");
    }
}

#[test]
fn other_notations_mean_the_same() {
    for (text, same) in [
        ("{1..4}", "{1, 2, 3, 4}"),
        ("{0, 2..4}", "{0, 2, 3, 4}"),
        ("limit(sin(x)/x, x, 0)", "1"),
        ("taylor(e^x, x, 0, 2)", "1 + x + x^2 / 2"),
        ("∑(k^2, k, 1, 3)", "14"),
        ("det({{1, 2}, {3, 4}})", "-2"),
    ] {
        assert_eq!(shown(&[text]).replace('−', "-"), same, "{text}");
    }
    close(height(&["-x if x < 0 else x^2"], -3.0), 3.0);
    close(height(&["-x if x < 0 else x^2"], 3.0), 9.0);
    assert!(height(&["x^2 for 0 < x < 2"], 3.0).is_nan());
    assert_eq!(
        problem(&["y'' = -y"]),
        "Write this equation as y′ = f(x, y)"
    );
}

/// The velocity that a line gives at (2, 3) or (2, 3, 5).
fn velocity(line: &Line) -> Option<Vec<f64>> {
    let [Object::Flow(f) | Object::Orbit { f, .. }, ..] = &line.objects[..] else {
        return None;
    };
    let mut velocity = vec![0.0; f.outputs()];
    Machine::new(f.clone()).point(&[2.0, 3.0, 5.0][..f.outputs()], &mut velocity);
    Some(velocity)
}

#[test]
fn equations_of_motion_can_be_written_in_many_ways() {
    for sheet in [
        &["x' = [0, 1; -1, 0] x"][..],
        &["x' = A x", "A = [0, 1; -1, 0]"],
        &["x' = Ax"],
        &["x'(t) = A x(t)"],
        &["dx/dt = A x"],
        &["X' = A X"],
        &["v' = A v"],
        &["y' = A y", "A = [0, 1; -1, 0]"],
        &["x' = -A^3 x + b - b"],
        &["x' = A (x - c) + A c", "c = (4, 1)"],
        &["v' = [v_2, -v_1]"],
        &["x' = [x_2, -x_1]"],
        &["x' = (y, -x)"],
        &["x' = F", "F(x, y) = [y, -x]"],
        &["(x', y') = (y, -x)"],
        &["(y', x') = (-x, y)"],
        &["[x'; y'] = A [x; y]"],
        &["x' = y, y' = -x"],
        &["{x' = y, y' = -x}"],
        &["dx/dt = y, dy/dt = -x"],
        &["x' = y", "y' = -x"],
        &["x'(t) = y(t)", "y'(t) = -x(t)"],
        &["x_1' = x_2", "x_2' = -x_1"],
        &["x_1' = y_1", "y_1' = -x_1"],
        &["θ' = ω", "ω' = -θ"],
        &["x' = v", "v' = -x"],
        &["x' = z", "z' = -x"],
        &["ω = 1", "θ' = ω", "ω' = -θ"],
        &["ode(A, P)"],
        &["ode(x' = A x, P)"],
        &["ode(dx/dt = A x, (1, 1))"],
        &["ode(x' = y, y' = -x, P)"],
        &["ode(y' = -x, x' = y, v)", "v = (1, 2)"],
        &["ode([y, -x], P)"],
        &["ode((x', y') = (y, -x), P)"],
    ] {
        let lines = lines(sheet);
        assert!(lines.iter().all(|l| l.problem.is_none()), "{sheet:?}");
        let mut found = lines.iter().filter_map(velocity);
        assert_eq!(found.next(), Some(vec![3.0, -2.0]), "{sheet:?}");
        assert_eq!(found.next(), None, "{sheet:?} is one flow");
    }
    for (sheet, expected) in [
        (&["v' = (0, 0, 1) × v"][..], [-3.0, 2.0, 0.0]),
        (
            &["x' = A x", "A = [1, 2, 0; 0, 1, 0; 3, 0, 1]"],
            [8.0, 3.0, 11.0],
        ),
        (&["x' = (y, -x, z)"], [3.0, -2.0, 5.0]),
        (
            &[
                "dx/dt = 10 (y - x)",
                "dy/dt = x (28 - z) - y",
                "dz/dt = x y",
            ],
            [10.0, 43.0, 6.0],
        ),
        (&["S' = -S I", "I' = S I - I", "R' = I"], [-6.0, 3.0, 3.0]),
        (&["x_1' = x_2", "x_2' = x_3", "x_3' = x_1"], [3.0, 5.0, 2.0]),
        (&["ode([0, 1, 0; -1, 0, 0; 0, 0, 1], P)"], [3.0, -2.0, 5.0]),
    ] {
        let lines = lines(sheet);
        assert_eq!(
            velocity(&lines[0]).as_deref(),
            Some(&expected[..]),
            "{sheet:?}"
        );
        assert!(lines[1..].iter().all(|l| velocity(l).is_none()));
    }
}

#[test]
fn equations_that_share_no_letters_stay_apart() {
    let flows =
        |sheet: &[&str]| -> Vec<Option<Vec<f64>>> { lines(sheet).iter().map(velocity).collect() };
    assert_eq!(
        flows(&["v' = 2 v", "x' = y", "w' = -w", "y' = -x"]),
        [
            Some(vec![4.0, 6.0]),
            Some(vec![3.0, -2.0]),
            Some(vec![-2.0, -3.0]),
            None
        ]
    );
    // y′ = f(x, y) alone keeps its slopes.
    let sheet = lines(&["y' = x - y", "θ' = ω", "ω' = -θ", "x' = [y, -x]"]);
    assert!(matches!(sheet[0].objects[..], [Object::Slopes(_)]));
    assert_eq!(velocity(&sheet[1]), Some(vec![3.0, -2.0]));
    assert_eq!(velocity(&sheet[3]), Some(vec![3.0, -2.0]));
    assert_eq!(sheet[2].system, [1, 2]);
    // y belongs on the vertical axis.
    assert_eq!(lines(&["y' = v", "v' = 7"])[0].system, [1, 0]);
}

#[test]
fn equations_of_motion_ask_for_what_they_need() {
    for (sheet, missing) in [
        (&["x' = A x"][..], &["A = [0, 1; -1, 0]"][..]),
        (
            &["x' = a A x + b"],
            &["a = 1", "A = [0, 1; -1, 0]", "b = (1, 1)"],
        ),
        (
            &["A = [1, 0, 0; 0, 1, 0; 0, 0, 1]", "x' = (A - k I) (x - c)"],
            &["k = 1", "I = [1, 0, 0; 0, 1, 0; 0, 0, 1]", "c = (1, 1, 1)"],
        ),
        (
            &["x' = a x + b y", "y' = c x"],
            &["a = 1", "b = 1", "c = 1"],
        ),
        (&["y' = k y"], &["k = 1"]),
        (&["ode(A, P)"], &["A = [0, 1; -1, 0]", "P = (2, 1)"]),
        (&["ode(x - y, P)"], &["P = (0, 1)"]),
        (&["ode(x' = (y, -x, z), P)"], &["P = (2, 1, 1)"]),
    ] {
        assert_eq!(last(sheet).missing, missing, "{sheet:?}");
        // What a line asks for makes it complete.
        let mut whole: Vec<&str> = sheet.to_vec();
        whole.extend(missing);
        for (text, line) in whole.iter().zip(lines(&whole)) {
            assert_eq!(line.problem, None, "{text}");
            assert!(line.missing.is_empty(), "{text}");
        }
    }
    for (sheet, message) in [
        (&["x' = y"][..], "Add y′ = … as well"),
        (&["x' = a x (3 - y)"], "Add y′ = … as well"),
        (&["x' = v"], "Add v′ = … as well"),
        (&["x_1' = x_2"], "Add x_2′ = … as well"),
        (&["z' = 1"], "Add x′ = … as well"),
        (&["θ' = ω"], "Add ω′ = … as well"),
        (&["θ' = k ω"], "Add the other equation as well"),
        (&["y' = foo(3)", "x' = y"], "Add y′ = … as well"),
        (&["y' = log()", "x' = y"], "y′ has a problem"),
        (
            &["y' = z", "x' = y", "z' = v", "v' = x"],
            "At most 3 equations can belong together",
        ),
        (&["x' = y, x' = x"], "There are two equations for x′"),
        (&["x' = y, y' = x'"], "x′ may only stand on the left"),
        (&["y' = y' + x"], "y′ may only stand on the left"),
        (&["x' + x = 0"], "Write this equation as x′ = …"),
        (
            &["A = [1, 2, 3; 4, 5, 6]", "x' = A x"],
            "This needs a matrix with 2 or 3 rows and as many columns",
        ),
        (
            &["x' = {1, 2}"],
            "This needs a vector with 2 or 3 entries instead of a list",
        ),
        (
            &["(x', y') = (y, -x, 1)"],
            "This needs a vector with 2 entries instead of a point with 3 coordinates",
        ),
        (
            &["ode(A, (1, 2, 3))"],
            "This needs a point with 2 coordinates",
        ),
        (
            &["ode(x' = [t, x], (0, 1))"],
            "This may only depend on x and y",
        ),
        (
            &["ode(y = x, (0, 1))"],
            "Write this equation as x′ = A x or y′ = f(x, y)",
        ),
        (&["ode((1, 2))"], "Write ode(f, P), ode(A, P)"),
    ] {
        assert_eq!(problem(sheet), message, "{sheet:?}");
        // The ω in θ′ = ω may still get an equation, so it is no slider yet.
        assert!(lines(sheet).pop().unwrap().missing.is_empty() || sheet[0].starts_with("ode"));
    }
}

#[test]
fn formulas_can_be_rewritten() {
    for (text, expected) in [
        ("expand((x + 1)^3)", "x^3 + 3x^2 + 3x + 1"),
        ("expand((x + y)^2 (x - y))", "x^3 + x^2 * y - x * y^2 - y^3"),
        ("expand((x + 1)^5 - x^5)", "5x^4 + 10x^3 + 10x^2 + 5x + 1"),
        ("factor(x^2 - 4)", "(x - 2) * (x + 2)"),
        ("factor(2x^3 - 6x + 4)", "2(x - 1)^2 * (x + 2)"),
        ("factor(x^4 + 4)", "(x^2 - 2x + 2) * (x^2 + 2x + 2)"),
        ("factor(x^2/2 - 2)", "(x - 2) * (x + 2) / 2"),
        ("factor(x^2 - 2)", "x^2 - 2"),
        ("factor(x^3 + x^2)", "x^2 * (x + 1)"),
        ("factor(x^3 - x)", "x * (x - 1) * (x + 1)"),
        ("simplify((x^2 - x) / x)", "x - 1"),
    ] {
        assert_eq!(shown(&[text]), expected, "{text}");
    }
    close(
        height(&["factor(x^3 - 7x + 6)"], 1.7),
        1.7f64.powi(3) - 7.0 * 1.7 + 6.0,
    );
    assert_eq!(
        problem(&["factor(sin(x))"]),
        "Only polynomials with one symbol can be factored"
    );
}

#[test]
fn integrals_along_a_curve_match_separate_ones() {
    for text in [
        "integral(sin(t^2), t, 0, x)",
        "integral(e^(-t^2), t, -inf, x)",
        "integral(1/t, t, -1, x)",
        "integral(cos(x t), t, 0, x)",
    ] {
        let line = last(&[text]);
        assert_eq!(line.shown, None, "{text} has no closed form");
        let [Object::Function { f, .. }, ..] = &line.objects[..] else {
            panic!("{text} draws {:?}", line.objects);
        };
        let up: Vec<f64> = (0..200).map(|i| -4.01 + 0.04 * f64::from(i)).collect();
        let down = up.iter().rev().copied().collect();
        let mixed = (0..200).map(|i| up[i * 73 % 200]).collect();
        for xs in [&up, &down, &mixed] {
            let mut ys = vec![0.0; xs.len()];
            Machine::new(f.clone()).run(&[xs], &mut [&mut ys]);
            for (x, y) in xs.iter().zip(ys) {
                let alone = Machine::new(f.clone()).at(&[*x]);
                let same = (y - alone).abs() < 1e-9 || y.is_nan() && alone.is_nan();
                assert!(same, "{text} at {x}: {y} is not {alone}");
            }
        }
    }
}
