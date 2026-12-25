mod common;

use common::fixture;
use meta_scf::Functional::{B3lypVwn5, B3lypVwnRpa, Pbe, Pbe0, Svwn5};
use meta_scf::{Functional, ScfError, XcInput, XcOutput, evaluate};
use serde_json::Value;

const ALL: [(Functional, &str); 5] = [
    (Svwn5, "svwn5"),
    (Pbe, "pbe"),
    (B3lypVwn5, "b3lyp5"),
    (B3lypVwnRpa, "b3lyp-rpa"),
    (Pbe0, "pbe0"),
];

fn numbers(value: &Value) -> Vec<f64> {
    let list = value.as_array().unwrap().iter();
    list.map(|x| x.as_f64().unwrap()).collect()
}

/// Densities up, down, and gradient products up-up, up-down, down-down.
fn at(f: Functional, x: [f64; 5]) -> XcOutput {
    evaluate(
        f,
        &XcInput {
            rho: [&x[..1], &x[1..2]],
            sigma: [&x[2..3], &x[3..4], &x[4..]],
        },
    )
}

fn derivatives(y: &XcOutput) -> [f64; 5] {
    let [up, down] = &y.v_rho;
    let [uu, ud, dd] = &y.v_sigma;
    [up[0], down[0], uu[0], ud[0], dd[0]]
}

#[track_caller]
fn assert_close(ours: f64, theirs: f64, what: &str) {
    let error = (ours - theirs).abs();
    assert!(error <= 1e-10 * theirs.abs(), "{what}: {ours} {theirs}");
}

#[test]
fn unpolarized_equals_reference() {
    let data = &fixture("functionals.json")["unpolarized"];
    let (rho, sigma) = (numbers(&data["rho"]), numbers(&data["sigma"]));
    let half: Vec<f64> = rho.iter().map(|x| x / 2.0).collect();
    let quarter: Vec<f64> = sigma.iter().map(|x| x / 4.0).collect();
    let input = XcInput {
        rho: [&half, &half],
        sigma: [&quarter, &quarter, &quarter],
    };
    for (f, name) in ALL {
        let y = evaluate(f, &input);
        let energy = numbers(&data[name]["energy"]);
        let v_rho = numbers(&data[name]["v_rho"]);
        for i in 0..rho.len() {
            assert_close(y.energy[i] / rho[i], energy[i], &format!("{name} e {i}"));
            for v in &y.v_rho {
                assert_close(v[i], v_rho[i], &format!("{name} v_rho {i}"));
            }
            if f.needs_gradient() {
                let sum: f64 = y.v_sigma.iter().map(|v| v[i]).sum();
                let expected = data[name]["v_sigma"][i].as_f64().unwrap();
                assert_close(sum / 4.0, expected, &format!("{name} v_sigma {i}"));
            }
        }
    }
}

#[test]
fn polarized_equals_reference() {
    let data = &fixture("functionals.json")["polarized"];
    let rho = [0, 1].map(|s| numbers(&data["rho"][s]));
    let sigma = [0, 1, 2].map(|s| numbers(&data["sigma"][s]));
    let input = XcInput {
        rho: [&rho[0], &rho[1]],
        sigma: [&sigma[0], &sigma[1], &sigma[2]],
    };
    for (f, name) in ALL {
        let y = evaluate(f, &input);
        let energy = numbers(&data[name]["energy"]);
        for i in 0..energy.len() {
            let total = rho[0][i] + rho[1][i];
            assert_close(y.energy[i] / total, energy[i], &format!("{name} e {i}"));
            for s in 0..2 {
                let expected = data[name]["v_rho"][s][i].as_f64().unwrap();
                assert_close(y.v_rho[s][i], expected, &format!("{name} v_rho {s} {i}"));
            }
            for s in 0..3 {
                let expected = if f.needs_gradient() {
                    data[name]["v_sigma"][s][i].as_f64().unwrap()
                } else {
                    0.0
                };
                let what = format!("{name} v_sigma {s} {i}");
                assert_close(y.v_sigma[s][i], expected, &what);
            }
        }
    }
}

#[test]
fn energies_of_the_plan() {
    let sigma = (0.1_f64.powi(2) + 0.05_f64.powi(2) + 0.02_f64.powi(2)) / 4.0;
    for (f, expected) in [
        (Svwn5, -0.556226330532),
        (Pbe, -0.555966709687),
        (B3lypVwn5, -0.440980477981),
        (B3lypVwnRpa, -0.444675743831),
    ] {
        let energy = at(f, [0.15, 0.15, sigma, sigma, sigma]).energy[0] / 0.3;
        assert!((energy - expected).abs() < 1e-10, "{f:?}: {energy}");
    }
}

#[test]
fn derivatives_match_finite_differences() {
    for (f, name) in ALL {
        for x in [
            [0.3, 0.2, 0.05, 0.01, 0.04],
            [0.01, 0.002, 1e-4, -2e-5, 3e-5],
            [2.0, 0.5, 3.0, -0.4, 0.6],
        ] {
            let exact = derivatives(&at(f, x));
            for (k, exact) in exact.into_iter().enumerate() {
                let step = 1e-4 * x[k].abs();
                let shifted = |by: f64| {
                    let mut x = x;
                    x[k] += by * step;
                    at(f, x).energy[0]
                };
                let difference = (8.0 * (shifted(1.0) - shifted(-1.0)) - shifted(2.0)
                    + shifted(-2.0))
                    / (12.0 * step);
                let error = (exact - difference).abs();
                assert!(
                    error < 1e-7 * exact.abs().max(1e-3),
                    "{name} {k}: {exact} {difference}"
                );
            }
        }
    }
}

#[test]
fn extreme_densities_give_finite_values() {
    for (f, name) in ALL {
        for x in [
            [0.0; 5],
            [0.3, 0.0, 0.1, 0.0, 0.0],
            [0.0, 0.3, 0.0, 0.0, 0.1],
            [1e-30, 1e-30, 1e-60, 1e-60, 1e-60],
            [0.3, 1e-30, 0.1, 1e-31, 1e-60],
            [1e-11, 1e-11, 1e-20, 1e-20, 1e-20],
            [1e-11, 0.0, 1e-8, 0.0, 0.0],
            [1e6, 1e6, 0.0, 0.0, 0.0],
            // Rounding can make a density slightly negative.
            [-1e-18, 1e-3, 1e-8, 1e-9, 1e-8],
        ] {
            let y = at(f, x);
            let finite = y.energy[0].is_finite() && derivatives(&y).iter().all(|v| v.is_finite());
            assert!(
                finite,
                "{name} {x:?}: {} {:?}",
                y.energy[0],
                derivatives(&y)
            );
            if x[0] + x[1] < 1e-12 {
                assert_eq!((y.energy[0], derivatives(&y)), (0.0, [0.0; 5]));
            }
        }
        // Mistakes must not vanish.
        assert!(at(f, [f64::NAN, 0.1, 0.0, 0.0, 0.0]).energy[0].is_nan());
    }
}

/// Swapping the spins swaps the derivatives.
#[test]
fn spins_are_equivalent() {
    for (f, name) in ALL {
        let y = at(f, [0.3, 0.1, 0.05, 0.01, 0.02]);
        let z = at(f, [0.1, 0.3, 0.02, 0.01, 0.05]);
        let ([a, b, aa, ab, bb], [c, d, cc, cd, dd]) = (derivatives(&y), derivatives(&z));
        assert_close(y.energy[0], z.energy[0], name);
        for (x, y) in [(a, d), (b, c), (aa, dd), (ab, cd), (bb, cc)] {
            assert!((x - y).abs() <= 1e-14, "{name}: {x} {y}");
        }
    }
}

#[test]
fn names() {
    for (f, name) in ALL {
        assert_eq!(Functional::parse(name), Ok(f));
        assert_eq!(Functional::parse(&name.to_uppercase()), Ok(f));
    }
    let shares = ALL.map(|(f, _)| f.exact_exchange());
    assert_eq!(shares, [0.0, 0.0, 0.2, 0.2, 0.25]);
    let gradients = ALL.map(|(f, _)| f.needs_gradient());
    assert_eq!(gradients, [false, true, true, true, true]);
}

#[test]
fn plain_b3lyp_asks_which() {
    let error = Functional::parse("B3LYP").unwrap_err();
    assert!(matches!(&error, ScfError::UnknownFunctional { name, .. } if name == "B3LYP"));
    let text = error.to_string();
    for word in ["b3lyp5", "GAMESS", "b3lyp-rpa", "Gaussian"] {
        assert!(text.contains(word), "{text}");
    }
    let text = Functional::parse("m06").unwrap_err().to_string();
    for (_, name) in ALL {
        assert!(text.contains(name), "{text}");
    }
}
