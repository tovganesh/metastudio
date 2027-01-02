//! Pairs of points that are close to each other.

use std::collections::HashMap;

use crate::molecule::distance;

/// All pairs `i < j` at most `within` apart, ordered by `j`, then by `i`.
///
/// The points are sorted into cubes with edges of `within`, so that each one is compared only
/// with those in its own and the neighbouring cubes.
pub(crate) fn near_pairs(points: &[[f64; 3]], within: f64) -> Vec<(usize, usize)> {
    let mut cubes: HashMap<[i64; 3], Vec<usize>> = HashMap::new();
    let mut pairs = Vec::new();
    for (j, &point) in points.iter().enumerate() {
        // Numbers too large for the type become its largest one.
        let cube = point.map(|x| (x / within).floor() as i64);
        let around = cube.map(|c| c.saturating_sub(1)..=c.saturating_add(1));
        let start = pairs.len();
        for x in around[0].clone() {
            for y in around[1].clone() {
                for z in around[2].clone() {
                    let earlier = cubes.get(&[x, y, z]).into_iter().flatten();
                    let near = earlier.filter(|&&i| distance(points[i], point) <= within);
                    pairs.extend(near.map(|&i| (i, j)));
                }
            }
        }
        pairs[start..].sort_unstable();
        cubes.entry(cube).or_default().push(j);
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_pairs(points: &[[f64; 3]], within: f64) -> Vec<(usize, usize)> {
        let mut pairs = Vec::new();
        for j in 0..points.len() {
            for i in 0..j {
                if distance(points[i], points[j]) <= within {
                    pairs.push((i, j));
                }
            }
        }
        pairs
    }

    /// Numbers from -10 to 10, the same in every run.
    fn points(count: usize) -> Vec<[f64; 3]> {
        let mut state = 20_270_102_u64;
        let mut next = || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 11) as f64 / (1_u64 << 53) as f64 * 20.0 - 10.0
        };
        (0..count).map(|_| [next(), next(), next()]).collect()
    }

    #[test]
    fn near_pairs_agree_with_comparing_all() {
        let points = points(400);
        for within in [1.0, 3.0, 30.0] {
            let expected = all_pairs(&points, within);
            assert!(!expected.is_empty());
            assert_eq!(near_pairs(&points, within), expected, "{within}");
        }
    }

    #[test]
    fn points_on_the_edge_of_a_cell_are_found() {
        let points = [[-1.0, 0.0, 0.0], [0.0; 3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]];
        assert_eq!(near_pairs(&points, 1.0), [(0, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn one_far_atom_costs_nothing() {
        assert_eq!(near_pairs(&[[0.0; 3], [1e9, 0.0, 0.0]], 0.1), []);
        // Too far for the number of a cell.
        let far = [[0.0; 3], [1e300, -1e300, 0.0], [1e300, -1e300, 0.0]];
        assert_eq!(near_pairs(&far, 0.1), [(1, 2)]);
    }
}
