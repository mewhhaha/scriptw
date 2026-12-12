//! Exact Number expressions over a bounded zero-based induction variable.
//! Keep the range of the original operations separate from the polynomial:
//! cancellation in the latter cannot make a rounded intermediate exact.
use super::MAX_SAFE_INTEGER;

#[derive(Clone, Copy)]
pub(super) struct Scalar {
    count: u32,
    lower: i64,
    upper: i64,
    // Coefficients in ascending powers of i, plus at most one remainder.
    polynomial: [i64; 3],
    remainder: Option<Remainder>,
}

#[derive(Clone, Copy)]
struct Remainder {
    start: i64,
    step: i64,
    modulus: i64,
    subtract: bool,
}

fn safe(value: i128) -> Option<i64> {
    let limit = i128::from(MAX_SAFE_INTEGER);
    (-limit..=limit).contains(&value).then_some(value as i64)
}

impl Scalar {
    pub(super) fn constant(n: i64) -> Option<Self> {
        safe(i128::from(n))?;
        Some(Self {
            count: u32::MAX,
            lower: n,
            upper: n,
            polynomial: [n, 0, 0],
            remainder: None,
        })
    }

    pub(super) fn index(count: u32) -> Option<Self> {
        Some(Self {
            count,
            lower: 0,
            upper: i64::from(count.checked_sub(1)?),
            polynomial: [0, 1, 0],
            remainder: None,
        })
    }

    pub(super) fn add(self, rhs: Self) -> Option<Self> {
        let lower = self.lower + rhs.lower;
        let upper = self.upper + rhs.upper;
        if lower < -MAX_SAFE_INTEGER || upper > MAX_SAFE_INTEGER {
            return None;
        }
        let mut polynomial = self.polynomial;
        for (lhs, rhs) in polynomial.iter_mut().zip(rhs.polynomial) {
            *lhs = lhs.checked_add(rhs)?;
        }
        let remainder = match (self.remainder, rhs.remainder) {
            (Some(_), Some(_)) => return None,
            (term, None) | (None, term) => term,
        };
        Some(Self {
            count: self.count.min(rhs.count),
            lower,
            upper,
            polynomial,
            remainder,
        })
    }

    pub(super) fn sub(self, mut rhs: Self) -> Option<Self> {
        // Algebraic negation only. With no negative-zero operands, an
        // exact zero from the original subtraction is always positive.
        (rhs.lower, rhs.upper) = (-rhs.upper, -rhs.lower);
        for coefficient in &mut rhs.polynomial {
            *coefficient = coefficient.checked_neg()?;
        }
        if let Some(term) = &mut rhs.remainder {
            term.subtract = !term.subtract;
        }
        self.add(rhs)
    }

    pub(super) fn mul(self, rhs: Self) -> Option<Self> {
        let contains_zero = |x: Self| x.lower <= 0 && x.upper >= 0;
        if self.remainder.is_some()
            || rhs.remainder.is_some()
            || (contains_zero(self) && rhs.lower < 0)
            || (contains_zero(rhs) && self.lower < 0)
        {
            // A negative factor times +0 could expose -0 in a projection.
            return None;
        }
        let mut lower = MAX_SAFE_INTEGER;
        let mut upper = -MAX_SAFE_INTEGER;
        for a in [self.lower, self.upper] {
            for b in [rhs.lower, rhs.upper] {
                let product = safe(i128::from(a) * i128::from(b))?;
                lower = lower.min(product);
                upper = upper.max(product);
            }
        }
        let mut polynomial = [0i64; 3];
        for (i, a) in self.polynomial.into_iter().enumerate() {
            for (j, b) in rhs.polynomial.into_iter().enumerate() {
                if a != 0 && b != 0 {
                    let coefficient = polynomial.get_mut(i + j)?;
                    *coefficient = coefficient.checked_add(a.checked_mul(b)?)?;
                }
            }
        }
        Some(Self {
            count: self.count.min(rhs.count),
            lower,
            upper,
            polynomial,
            remainder: None,
        })
    }

    pub(super) fn rem(self, rhs: Self) -> Option<Self> {
        let [start, step, square] = self.polynomial;
        // A nonnegative dividend gives Euclidean residues and cannot
        // produce -0. A variable or zero divisor needs general JS semantics.
        if self.lower < 0
            || step < 0
            || square != 0
            || self.remainder.is_some()
            || rhs.lower != rhs.upper
            || rhs.lower == 0
        {
            return None;
        }
        let modulus = rhs.lower.abs();
        Some(Self {
            count: self.count.min(rhs.count),
            lower: 0,
            upper: self.upper.min(modulus - 1),
            polynomial: [0; 3],
            remainder: Some(Remainder {
                start,
                step,
                modulus,
                subtract: false,
            }),
        })
    }

    /// Numerical ascending order of an affine prefix is either unchanged
    /// or the same progression traversed from the last element.
    pub(super) fn ascending(self, count: u32) -> Option<Self> {
        if self.polynomial[2] != 0 || self.remainder.is_some() {
            return None;
        }
        let first = self.at(0)?;
        let last = self.at(count.checked_sub(1)?)?;
        let lower = first.min(last);
        Some(Self {
            count,
            lower,
            upper: first.max(last),
            polynomial: [lower, self.polynomial[1].checked_abs()?, 0],
            remainder: None,
        })
    }

    pub(super) fn at(self, i: u32) -> Option<i64> {
        if i >= self.count {
            return None;
        }
        let i = i128::from(i);
        let [a, b, c] = self.polynomial.map(i128::from);
        // Even i64 coefficients fit this evaluation in i128 because
        // 1 + i + i² < 2^64 over the entire u32 index range.
        let mut value = a + i * (b + i * c);
        if let Some(term) = self.remainder {
            let residue =
                (i128::from(term.start) + i * i128::from(term.step)) % i128::from(term.modulus);
            value += if term.subtract { -residue } else { residue };
        }
        safe(value)
    }

    pub(super) fn sum(self, count: u32, seed: i64) -> Option<i64> {
        if count > self.count {
            return None;
        }
        let n = i128::from(count);
        let seed = i128::from(seed);
        safe(seed)?;
        // A one-sign sequence is monotone in the accumulator, so checking
        // both ends suffices. Otherwise enclose every prefix, even when
        // the final sum would happen to cancel a transient overflow.
        if self.lower < 0 && self.upper > 0 {
            safe(seed + n * i128::from(self.lower))?;
            safe(seed + n * i128::from(self.upper))?;
        }
        let [a, b, c] = self.polynomial.map(i128::from);
        let linear = n * (n - 1) / 2;
        let squares = n * (n - 1) * (2 * n - 1) / 6;
        let mut sum = (seed + a * n + b * linear).checked_add(c.checked_mul(squares)?)?;
        if let Some(term) = self.remainder {
            let residue = term.sum(n);
            sum = sum.checked_add(if term.subtract { -residue } else { residue })?;
        }
        safe(sum)
    }
}

impl Remainder {
    fn sum(self, mut n: i128) -> i128 {
        let mut a = i128::from(self.step);
        let mut b = i128::from(self.start);
        let mut m = i128::from(self.modulus);
        let total = n * b + n * (n - 1) / 2 * a;
        // Sum (a*i+b) % m by subtracting m times the floor sum. After
        // removing whole multiples, transpose the lattice points under
        // the line, exchanging slope and modulus as in Euclid's algorithm.
        // Quotients are nonnegative and their sum cannot exceed total.
        let mut quotients = 0;
        loop {
            quotients += n * (n - 1) / 2 * (a / m) + n * (b / m);
            a %= m;
            b %= m;
            let top = a * n + b;
            if top < m {
                break;
            }
            n = top / m;
            b = top % m;
            std::mem::swap(&mut a, &mut m);
        }
        total - i128::from(self.modulus) * quotients
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: i64) -> Scalar {
        Scalar::constant(n).unwrap()
    }

    #[test]
    fn sums_match_sequential_integer_prefixes() {
        let i = Scalar::index(512).unwrap();
        let x = i.add(c(1)).unwrap();
        let square = x.mul(x).unwrap();
        let mut sum = -2;
        for n in 0..=512 {
            assert_eq!(square.sum(n, -2), Some(sum));
            sum += (i64::from(n) + 1).pow(2);
        }
        for (start, step, divisor) in [(0, 7, 101), (37, 100, 8), (9, 0, -7), (0, 1, 1)] {
            let term = i
                .mul(c(step))
                .unwrap()
                .add(c(start))
                .unwrap()
                .rem(c(divisor))
                .unwrap();
            let mut sum = 0;
            for n in 0..512 {
                let k = i64::from(n);
                let residue = (start + k * step) % divisor;
                assert_eq!(term.at(n), Some(residue));
                sum += residue;
                let linear = k * (k + 1) / 2;
                assert_eq!(i.add(term).unwrap().sum(n + 1, 0), Some(linear + sum));
                assert_eq!(i.sub(term).unwrap().sum(n + 1, 0), Some(linear - sum));
            }
        }
    }

    #[test]
    fn sort_reverses_only_the_admitted_prefix() {
        let descending = c(2).sub(Scalar::index(7).unwrap()).unwrap();
        let sorted = descending.ascending(4).unwrap();
        assert_eq!(sorted.at(0), Some(-1));
        assert_eq!(sorted.at(3), Some(2));
        assert_eq!(sorted.at(4), None);
        assert!(descending.ascending(8).is_none());
    }

    #[test]
    fn reject_unsafe_intermediates_and_signed_zero() {
        let i = Scalar::index(3).unwrap();
        let mixed = c(1).sub(i).unwrap();
        assert_eq!(mixed.sum(3, 0), Some(0));
        assert_eq!(mixed.sum(3, MAX_SAFE_INTEGER), None);
        assert!(i.add(c(MAX_SAFE_INTEGER)).is_none());
        assert!(i.mul(c(-1)).is_none());
        assert!(c(-6).rem(c(3)).is_none());
        assert!(i.rem(c(0)).is_none());
        assert!(Scalar::constant(i64::MIN).is_none());
    }
}

impl Scalar {
    pub(super) fn prefix_magnitude(self, max: u32) -> Option<i128> {
        if max > self.count || self.remainder.is_some_and(|r| r.modulus > 256) {
            return None;
        }
        Some(i128::from(self.lower.abs().max(self.upper.abs())) * i128::from(max))
    }

    /// Add the first n values to the i64 accumulator on the stack. PrefixSum
    /// proves every original Number result exact. Products after division
    /// may wrap modulo 2^64 because only the final safe integer is observed.
    pub(super) fn emit_sum(self, f: &mut super::Function, count: u32, scratch: u32) {
        use wasm_encoder::Instruction::*;
        for (degree, coefficient) in self.polynomial.into_iter().enumerate() {
            if coefficient == 0 {
                continue;
            }
            f.instruction(&LocalGet(count));
            if degree >= 1 {
                f.instruction(&LocalGet(count))
                    .instruction(&I64Const(1))
                    .instruction(&I64Sub)
                    .instruction(&I64Mul);
                if degree == 2 {
                    f.instruction(&LocalGet(count))
                        .instruction(&I64Const(2))
                        .instruction(&I64Mul)
                        .instruction(&I64Const(1))
                        .instruction(&I64Sub)
                        .instruction(&I64Mul);
                }
                f.instruction(&I64Const(if degree == 1 { 2 } else { 6 }))
                    .instruction(&I64DivU);
            }
            if coefficient != 1 {
                f.instruction(&I64Const(coefficient)).instruction(&I64Mul);
            }
            f.instruction(&I64Add);
        }
        if let Some(r) = self.remainder {
            // Every modulus terms the residue repeats. Sum whole periods
            // algebraically, then visit at most 255 remaining terms.
            let op = if r.subtract { I64Sub } else { I64Add };
            f.instruction(&LocalGet(count))
                .instruction(&I64Const(r.modulus))
                .instruction(&I64DivU)
                .instruction(&I64Const(r.sum(i128::from(r.modulus)) as i64))
                .instruction(&I64Mul)
                .instruction(&op);
            f.instruction(&LocalGet(count))
                .instruction(&I64Const(r.modulus))
                .instruction(&I64RemU)
                .instruction(&LocalSet(scratch));
            // Carry the accumulator in a local across the loop boundary.
            f.instruction(&LocalSet(scratch + 1));
            f.instruction(&Block(wasm_encoder::BlockType::Empty))
                .instruction(&Loop(wasm_encoder::BlockType::Empty))
                .instruction(&LocalGet(scratch))
                .instruction(&I64Eqz)
                .instruction(&BrIf(1))
                .instruction(&LocalGet(scratch + 1))
                .instruction(&LocalGet(scratch))
                .instruction(&I64Const(1))
                .instruction(&I64Sub)
                .instruction(&LocalTee(scratch))
                .instruction(&I64Const(r.step % r.modulus))
                .instruction(&I64Mul)
                .instruction(&I64Const(r.start % r.modulus))
                .instruction(&I64Add)
                .instruction(&I64Const(r.modulus))
                .instruction(&I64RemU)
                .instruction(&op)
                .instruction(&LocalSet(scratch + 1))
                .instruction(&Br(0))
                .instruction(&End)
                .instruction(&End)
                .instruction(&LocalGet(scratch + 1));
        }
    }
}
