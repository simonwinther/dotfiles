//! Every built-in function: its names, how to write it, and what it does.
use crate::{
    algebra, calculus,
    eval::{Eval, Outcome},
    geometry,
    graph::{Graph, Id},
    math::{One, Two},
    motion,
    syntax::Expr,
};
use std::f64::consts::PI;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Functions,
    Vectors,
    Matrices,
    Calculus,
    Shapes,
    Data,
}
impl Group {
    pub const ALL: [(Group, &'static str); 6] = [
        (Group::Functions, "Functions"),
        (Group::Vectors, "Vectors"),
        (Group::Matrices, "Matrices"),
        (Group::Calculus, "Calculus"),
        (Group::Shapes, "Shapes"),
        (Group::Data, "Data"),
    ];
}

#[derive(Clone, Copy)]
pub enum Run {
    /// One number, or each number of a vector, matrix or list.
    One(One),
    Map(fn(&mut Graph, Id) -> Id),
    Two(Two),
    /// Anything that looks at its arguments itself.
    Any(fn(&mut Eval, &[Expr]) -> Outcome),
}

pub struct Function {
    pub names: &'static [&'static str],
    pub usage: &'static str,
    pub about: &'static str,
    pub group: Group,
    pub run: Run,
}
impl std::fmt::Debug for Function {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.names[0])
    }
}
impl Function {
    /// Whether it can stand before its argument without parentheses.
    pub fn is_plain(&self) -> bool {
        matches!(self.run, Run::One(_) | Run::Map(_))
    }
}

/// GeoGebra's commands start with a capital letter, as in Intersect(f, g). Words in capitals
/// only, such as LU, are products of matrices.
fn command(word: &str) -> Option<String> {
    let mut letters = word.chars();
    let is_command = letters.next().is_some_and(char::is_uppercase)
        && letters.next().is_some_and(char::is_lowercase);
    is_command.then(|| word.to_lowercase())
}

pub fn find(name: &str) -> Option<&'static Function> {
    let known = |name: &str| FUNCTIONS.iter().find(|f| f.names.contains(&name));
    known(name).or_else(|| known(&command(name)?))
}

/// The usual name of a function that has several.
pub fn first_name(name: &str) -> &str {
    find(name).map_or(name, |f| f.names[0])
}

/// Whether the result is a formula that can take values itself, as in diff(f)(3).
pub fn gives_formula(name: &str, args: usize) -> bool {
    match first_name(name) {
        // Between two bounds it is a number.
        "integral" => args < 3,
        name => [
            "diff",
            "taylor",
            "tangent",
            "fit",
            "grad",
            "divergence",
            "curl",
            "laplacian",
            "jacobian",
            "hessian",
        ]
        .contains(&name),
    }
}

/// Functions that start with what someone typed, the closest names first.
pub fn complete(typed: &str) -> Vec<&'static Function> {
    let command = command(typed);
    let typed = command.as_deref().unwrap_or(typed);
    let mut found: Vec<(usize, &Function)> = FUNCTIONS
        .iter()
        .filter_map(|f| {
            let best = f
                .names
                .iter()
                .filter(|n| n.starts_with(typed))
                .map(|n| n.len())
                .min()?;
            Some((best, f))
        })
        .collect();
    found.sort_by_key(|(length, _)| *length);
    found.into_iter().map(|(_, f)| f).collect()
}

pub fn inverse(name: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 7] = [
        ("sin", "asin"),
        ("cos", "acos"),
        ("tan", "atan"),
        ("sinh", "asinh"),
        ("cosh", "acosh"),
        ("tanh", "atanh"),
        ("exp", "ln"),
    ];
    PAIRS.iter().find_map(|(a, b)| match name {
        n if n == *a => Some(*b),
        n if n == *b => Some(*a),
        _ => None,
    })
}

fn over(g: &mut Graph, op: One, a: Id) -> Id {
    let below = g.one(op, a);
    let unit = g.constant(1.0);
    g.two(Two::Div, unit, below)
}
fn plus(g: &mut Graph, a: Id, b: f64) -> Id {
    let b = g.constant(b);
    g.two(Two::Add, a, b)
}
fn times(g: &mut Graph, a: Id, b: f64) -> Id {
    let b = g.constant(b);
    g.two(Two::Mul, a, b)
}
fn sigmoid(g: &mut Graph, a: Id) -> Id {
    let minus = g.one(One::Neg, a);
    let falling = g.one(One::Exp, minus);
    let below = plus(g, falling, 1.0);
    let unit = g.constant(1.0);
    g.two(Two::Div, unit, below)
}
fn sinc(g: &mut Graph, a: Id) -> Id {
    let turn = times(g, a, PI);
    let sine = g.one(One::Sin, turn);
    let ratio = g.two(Two::Div, sine, turn);
    let zero = g.constant(0.0);
    let unit = g.constant(1.0);
    let middle = g.two(Two::Equal, a, zero);
    g.choose(middle, unit, ratio)
}
fn relu(g: &mut Graph, a: Id) -> Id {
    let zero = g.constant(0.0);
    g.two(Two::Max, a, zero)
}
fn softplus(g: &mut Graph, a: Id) -> Id {
    let grown = g.one(One::Exp, a);
    let above = plus(g, grown, 1.0);
    g.one(One::Ln, above)
}
/// The normal distribution's share below a value.
pub fn share(g: &mut Graph, a: Id) -> Id {
    let scaled = times(g, a, 0.5f64.sqrt());
    let erf = g.one(One::Erf, scaled);
    let above = plus(g, erf, 1.0);
    times(g, above, 0.5)
}

macro_rules! table {
    ($($group:ident { $([$($name:literal)+] $usage:literal $about:literal $run:expr;)+ })+) => {
        pub static FUNCTIONS: &[Function] = &[$($(Function {
            names: &[$($name),+],
            usage: $usage,
            about: $about,
            group: Group::$group,
            run: $run,
        },)+)+];
    };
}

table! {
    Functions {
        ["sin"] "sin(x)" "Sine" Run::One(One::Sin);
        ["cos"] "cos(x)" "Cosine" Run::One(One::Cos);
        ["tan"] "tan(x)" "Tangent" Run::One(One::Tan);
        ["asin" "arcsin"] "asin(x)" "Inverse sine" Run::One(One::Asin);
        ["acos" "arccos"] "acos(x)" "Inverse cosine" Run::One(One::Acos);
        ["atan" "arctan"] "atan(x)" "Inverse tangent" Run::One(One::Atan);
        ["atan2" "arctan2"] "atan2(y, x)" "Angle of the position (x, y)" Run::Two(Two::Atan2);
        ["sec"] "sec(x)" "Secant" Run::Map(|g, a| over(g, One::Cos, a));
        ["csc"] "csc(x)" "Cosecant" Run::Map(|g, a| over(g, One::Sin, a));
        ["cot"] "cot(x)" "Cotangent" Run::Map(|g, a| over(g, One::Tan, a));
        ["sinh"] "sinh(x)" "Hyperbolic sine" Run::One(One::Sinh);
        ["cosh"] "cosh(x)" "Hyperbolic cosine" Run::One(One::Cosh);
        ["tanh"] "tanh(x)" "Hyperbolic tangent" Run::One(One::Tanh);
        ["asinh" "arcsinh"] "asinh(x)" "Inverse hyperbolic sine" Run::One(One::Asinh);
        ["acosh" "arccosh"] "acosh(x)" "Inverse hyperbolic cosine" Run::One(One::Acosh);
        ["atanh" "arctanh"] "atanh(x)" "Inverse hyperbolic tangent" Run::One(One::Atanh);
        ["exp"] "exp(x)" "Exponential function" Run::One(One::Exp);
        ["ln"] "ln(x)" "Natural logarithm" Run::One(One::Ln);
        ["log"] "log(x), log(base, x)" "Natural logarithm, or one with a base" Run::Any(calculus::log);
        ["log2"] "log2(x)" "Logarithm with base 2" Run::One(One::Log2);
        ["log10" "lg"] "log10(x)" "Logarithm with base 10" Run::One(One::Log10);
        ["sqrt"] "sqrt(x)" "Square root" Run::One(One::Sqrt);
        ["cbrt"] "cbrt(x)" "Cube root" Run::One(One::Cbrt);
        ["root" "nroot"] "root(x, n)" "Root with any index" Run::Any(calculus::root);
        ["abs" "absolute" "fabs"] "abs(x)" "Distance from zero" Run::One(One::Abs);
        ["sign" "sgn"] "sign(x)" "−1, 0 or 1" Run::One(One::Sign);
        ["floor"] "floor(x)" "Round down" Run::One(One::Floor);
        ["ceil"] "ceil(x)" "Round up" Run::One(One::Ceil);
        ["round" "around"] "round(x, digits)" "Round to the nearest" Run::Any(calculus::round);
        ["trunc" "fix"] "trunc(x)" "Drop the decimals" Run::One(One::Trunc);
        ["rint"] "rint(x)" "Round to a whole number" Run::One(One::Round);
        ["min" "minimum"] "min(a, b, …)" "Smallest value" Run::Any(geometry::least);
        ["max" "maximum"] "max(a, b, …)" "Largest value" Run::Any(geometry::most);
        ["clamp" "clip"] "clamp(x, low, high)" "Keep a value within bounds" Run::Any(calculus::clamp);
        ["if" "where"] "if(condition, a, b)" "Choose between two formulas" Run::Any(calculus::choose);
        ["mod" "remainder"] "mod(a, b)" "Remainder with the divisor's sign" Run::Two(Two::Mod);
        ["fmod"] "fmod(a, b)" "Remainder with the dividend's sign" Run::Two(Two::Rem);
        ["gcd"] "gcd(a, b)" "Greatest common divisor" Run::Two(Two::Gcd);
        ["lcm"] "lcm(a, b)" "Least common multiple" Run::Any(calculus::lcm);
        ["hypot"] "hypot(a, b)" "Length of the hypotenuse" Run::Two(Two::Hypot);
        ["pow" "power"] "pow(a, b)" "a to the power b" Run::Two(Two::Pow);
        ["square"] "square(x)" "x · x" Run::Map(|g, a| g.two(Two::Mul, a, a));
        ["exp2"] "exp2(x)" "2 to the power x" Run::Map(|g, a| { let two = g.constant(2.0); g.two(Two::Pow, two, a) });
        ["expm1"] "expm1(x)" "exp(x) − 1" Run::Map(|g, a| { let e = g.one(One::Exp, a); plus(g, e, -1.0) });
        ["log1p"] "log1p(x)" "ln(1 + x)" Run::Map(|g, a| { let b = plus(g, a, 1.0); g.one(One::Ln, b) });
        ["degrees" "rad2deg"] "degrees(x)" "Radians to degrees" Run::Map(|g, a| times(g, a, 180.0 / PI));
        ["radians" "deg2rad"] "radians(x)" "Degrees to radians" Run::Map(|g, a| times(g, a, PI / 180.0));
        ["heaviside" "step"] "heaviside(x)" "0 below zero and 1 above it" Run::Any(calculus::heaviside);
        ["sinc"] "sinc(x)" "sin(πx) / πx" Run::Map(sinc);
        ["sigmoid" "logistic"] "sigmoid(x)" "1 / (1 + e^−x)" Run::Map(sigmoid);
        ["relu"] "relu(x)" "max(x, 0)" Run::Map(relu);
        ["softplus"] "softplus(x)" "ln(1 + e^x)" Run::Map(softplus);
        ["gelu"] "gelu(x)" "x weighted by the normal distribution" Run::Map(|g, a| { let s = share(g, a); g.two(Two::Mul, a, s) });
        ["softmax"] "softmax(v)" "Turn scores into shares" Run::Any(algebra::softmax);
        ["gamma"] "gamma(x)" "Factorial of x − 1 for any number" Run::One(One::Gamma);
        ["lngamma"] "lngamma(x)" "Logarithm of gamma" Run::One(One::LnGamma);
        ["factorial"] "factorial(n)" "n!" Run::Map(|g, a| { let b = plus(g, a, 1.0); g.one(One::Gamma, b) });
        ["binomial" "choose" "nCr"] "binomial(n, k)" "Ways to choose k of n" Run::Any(calculus::binomial);
        ["erf"] "erf(x)" "Error function" Run::One(One::Erf);
        ["normal"] "normal(x, mean, deviation)" "Bell curve" Run::Any(calculus::normal);
        ["normalcdf"] "normalcdf(x, mean, deviation)" "Share below x in a bell curve" Run::Any(calculus::normal_share);
        ["isnan"] "isnan(x)" "1 where a value is undefined" Run::One(One::IsNan);
        ["isinf"] "isinf(x)" "1 where a value is infinite" Run::One(One::IsInfinite);
        ["isfinite"] "isfinite(x)" "1 where a value is a number" Run::Map(|g, a| {
            let (nan, inf) = (g.one(One::IsNan, a), g.one(One::IsInfinite, a));
            let either = g.two(Two::Or, nan, inf);
            g.one(One::Not, either)
        });
        ["logical_not"] "logical_not(a)" "not a" Run::One(One::Not);
        ["logical_and"] "logical_and(a, b)" "a and b" Run::Two(Two::And);
        ["logical_or"] "logical_or(a, b)" "a or b" Run::Two(Two::Or);
        ["logical_xor"] "logical_xor(a, b)" "Either, but not both" Run::Any(calculus::either);
    }
    Vectors {
        ["vector" "arrow"] "vector(A, B)" "Arrow from A to B" Run::Any(geometry::vector);
        ["dot"] "dot(u, v)" "Dot product" Run::Any(algebra::dot);
        ["cross"] "cross(u, v)" "Cross product" Run::Any(algebra::cross);
        ["norm"] "norm(v)" "Length of a vector" Run::Any(algebra::norm);
        ["length"] "length(v), length(list)" "Length of a vector, or number of items" Run::Any(algebra::length);
        ["unit" "normalize" "unitvector"] "unit(v)" "Same direction with length 1" Run::Any(algebra::unit);
        ["angle"] "angle(u, v)" "Angle between vectors or at a corner" Run::Any(geometry::angle);
        ["proj" "project"] "proj(u, v)" "Projection of u onto v" Run::Any(algebra::project);
        ["perp" "perpendicularvector"] "perp(v)" "Turned by 90°" Run::Any(algebra::perpendicular);
        ["components"] "components(v)" "Horizontal and vertical parts" Run::Any(geometry::components);
        ["span"] "span(u, v)" "Parallelogram and its area" Run::Any(geometry::span);
    }
    Matrices {
        ["det" "determinant"] "det(A)" "Determinant" Run::Any(algebra::determinant);
        ["inv" "inverse" "invert"] "inv(A)" "Matrix that undoes A" Run::Any(algebra::inverse);
        ["transpose"] "transpose(A)" "Rows and columns swapped" Run::Any(algebra::transpose);
        ["trace" "tr"] "trace(A)" "Sum of the diagonal" Run::Any(algebra::trace);
        ["rank" "matrixrank"] "rank(A)" "Number of independent rows" Run::Any(algebra::rank);
        ["rref" "reducedrowechelonform"] "rref(A)" "Reduced row echelon form" Run::Any(algebra::reduced);
        ["solve" "nsolve"] "solve(A, b), solve(equations)" "Solution of A x = b or of equations" Run::Any(algebra::solve);
        ["eigenvalues" "eig" "eigvals"] "eigenvalues(A)" "How much A stretches its eigenvectors" Run::Any(algebra::eigenvalues);
        ["eigenvectors" "eigvecs"] "eigenvectors(A)" "Directions that A only stretches" Run::Any(algebra::eigenvectors);
        ["nullspace" "kernel"] "nullspace(A)" "Vectors that A sends to zero" Run::Any(algebra::null_space);
        ["lu" "ludecomposition"] "lu(A)" "Factors P, L and U with P A = L U" Run::Any(algebra::lu);
        ["qr" "qrdecomposition"] "qr(A)" "Factors Q and R with A = Q R" Run::Any(algebra::qr);
        ["svd"] "svd(A)" "Factors U, S and V with A = U S Vᵀ" Run::Any(algebra::svd);
        ["identity" "eye"] "identity(n)" "Identity matrix" Run::Any(algebra::identity);
        ["diag"] "diag(a, b, …)" "Diagonal matrix" Run::Any(algebra::diagonal);
        ["rotation" "rot"] "rotation(angle)" "Matrix that turns the plane" Run::Any(algebra::rotation);
        ["reflection"] "reflection(angle)" "Mirror along a line through the origin" Run::Any(algebra::reflection);
        ["scaling"] "scaling(a, b)" "Matrix that stretches each axis" Run::Any(algebra::diagonal);
        ["shear"] "shear(a)" "Matrix that slides rows sideways" Run::Any(algebra::shear);
    }
    Calculus {
        ["diff" "derivative"] "diff(f), diff(f, x, n)" "Derivative" Run::Any(calculus::derivative);
        ["integral" "int"] "integral(f, a, b)" "Area under a curve" Run::Any(calculus::integral);
        ["limit" "lim"] "limit(f, a)" "Value that f approaches" Run::Any(calculus::limit);
        ["tangent"] "tangent(f, a)" "Line that touches f at a" Run::Any(calculus::tangent);
        ["taylor" "taylorpolynomial"] "taylor(f, a, degree)" "Polynomial that matches f near a" Run::Any(calculus::taylor);
        ["simplify"] "simplify(f)" "Shorter form of a formula" Run::Any(calculus::simplify);
        ["expand"] "expand(f)" "Products multiplied out" Run::Any(calculus::expand);
        ["factor"] "factor(f)" "Polynomial as a product" Run::Any(calculus::factor);
        ["roots" "zeros"] "roots(f), roots(f, a, b)" "Where f is zero" Run::Any(calculus::roots);
        ["extrema" "extremum"] "extrema(f)" "Highest and lowest points" Run::Any(calculus::extrema);
        ["inflections" "inflectionpoint"] "inflections(f)" "Where the bending changes side" Run::Any(calculus::inflections);
        ["intersect" "intersection"] "intersect(f, g)" "Where two curves or surfaces meet" Run::Any(calculus::intersect);
        ["area"] "area(f, g), area(f, g, a, b)" "What two curves enclose" Run::Any(calculus::area);
        ["sum"] "sum(k², k, 1, n), sum(list)" "All terms added up" Run::Any(calculus::sum);
        ["product" "prod"] "product(k, k, 1, n)" "All terms multiplied" Run::Any(calculus::product);
        ["seq" "sequence"] "seq((k, k²), k, 1, 9)" "List with one item for each k" Run::Any(calculus::sequence);
        ["arclength"] "arclength(f, a, b)" "Length of a curve" Run::Any(calculus::arc_length);
        ["grad" "gradient"] "grad(f)" "Direction of steepest ascent" Run::Any(calculus::gradient);
        ["divergence"] "divergence(F)" "How much a field spreads out" Run::Any(calculus::divergence);
        ["curl"] "curl(F)" "How much a field turns" Run::Any(calculus::curl);
        ["laplacian"] "laplacian(f)" "Divergence of the gradient" Run::Any(calculus::laplacian);
        ["jacobian"] "jacobian(F)" "Matrix of all first derivatives" Run::Any(calculus::jacobian);
        ["hessian"] "hessian(f)" "Matrix of all second derivatives" Run::Any(calculus::hessian);
        ["slopefield"] "slopefield(f)" "Slopes of y′ = f(x, y)" Run::Any(motion::slope_field);
        ["ode"] "ode(f, P), ode(A, P)" "Path through P where y′ = f(x, y) or x′ = A x" Run::Any(motion::ode);
    }
    Shapes {
        ["point"] "point(x, y)" "Point with these coordinates" Run::Any(geometry::point);
        ["segment"] "segment(A, B)" "Segment and its length" Run::Any(geometry::segment);
        ["distance" "dist"] "distance(A, B)" "Distance between points" Run::Any(geometry::segment);
        ["midpoint"] "midpoint(A, B)" "Point halfway" Run::Any(geometry::midpoint);
        ["line"] "line(A, B)" "Line through two points" Run::Any(geometry::line);
        ["circle"] "circle(A, radius), circle(A, B, C)" "Circle around a point" Run::Any(geometry::circle);
        ["sphere"] "sphere(A, radius)" "Sphere around a point" Run::Any(geometry::circle);
        ["polygon" "triangle"] "polygon(A, B, C, …)" "Polygon and its area" Run::Any(geometry::polygon);
        ["plane"] "plane(A, B, C), plane(A, n)" "Plane through points, or across a vector" Run::Any(geometry::plane);
        ["curve"] "curve((cos t, t), t, 0, 9)" "Path of a moving point" Run::Any(geometry::curve);
        ["surface"] "surface(P, u, 0, 1, v, 0, 1)" "Surface with two parameters" Run::Any(geometry::surface);
    }
    Data {
        ["points"] "points(xs, ys)" "Points from two lists" Run::Any(geometry::points);
        ["fit" "fitpoly" "fitline"] "fit(points, degree)" "Closest polynomial" Run::Any(geometry::fit);
        ["mean" "average"] "mean(list)" "Average" Run::Any(geometry::mean);
        ["median"] "median(list)" "Middle value" Run::Any(geometry::median);
        ["variance" "var"] "variance(list)" "Average squared distance from the mean" Run::Any(geometry::variance);
        ["std" "deviation" "sd" "stdev"] "std(list)" "Standard deviation" Run::Any(geometry::deviation);
        ["sort"] "sort(list)" "Smallest first" Run::Any(geometry::sort);
        ["count" "len"] "count(list)" "Number of items" Run::Any(geometry::count);
        ["element"] "element(list, n)" "One item, counted from 1" Run::Any(geometry::element);
        ["histogram"] "histogram(list, bins)" "Bars that count values" Run::Any(geometry::histogram);
        ["linspace"] "linspace(a, b, n)" "Evenly spaced numbers" Run::Any(geometry::linspace);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn names_are_unique_and_texts_follow_the_style() {
        let mut seen = HashSet::new();
        for f in FUNCTIONS {
            assert!(
                f.names.iter().all(|n| seen.insert(*n)),
                "{f:?} is listed twice"
            );
            assert!(f.usage.starts_with(f.names[0]), "{f:?}");
            assert!(!f.about.ends_with('.'), "{f:?}");
        }
    }

    #[test]
    fn completion_prefers_short_names() {
        let names = |typed: &str| {
            complete(typed)
                .iter()
                .map(|f| f.names[0])
                .collect::<Vec<_>>()
        };
        assert_eq!(names("ei"), ["eigenvalues", "eigenvectors"]);
        assert_eq!(names("sq")[0], "sqrt");
        assert!(names("qqq").is_empty());
        assert_eq!(names("Inters"), ["intersect"]);
    }

    #[test]
    fn commands_from_geogebra_are_known_but_products_stay_products() {
        for (typed, name) in [
            ("Intersect", "intersect"),
            ("Derivative", "diff"),
            ("InflectionPoint", "inflections"),
            ("ReducedRowEchelonForm", "rref"),
            ("If", "if"),
        ] {
            assert_eq!(find(typed).unwrap().names[0], name);
        }
        for product in ["LU", "QR", "AB", "Ax", "xSin"] {
            assert!(find(product).is_none(), "{product}");
        }
    }
}
