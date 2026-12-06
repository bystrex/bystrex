//! Basket rules: what a rule does to the unit prices of basket rows, in what
//! order rules apply, and when the chain stops. No database: the caller picks
//! the rules whose conditions hold and the rows each rule touches.
//!
//! Prices are minor units; every division rounds half away from zero, so a
//! result matches the cents the buyer sees.

use super::Fixed;

/// One per cent in [`Action::Percent`] and [`Action::Markup`] units:
/// percentages are kept with four decimals, 7% is `70_000`.
pub const PERCENT: i64 = 10_000;

/// What a rule does to the unit price of each row it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A percentage of the unit price off.
    Percent(i64),
    /// An amount off each unit. With `to_zero`, a larger amount brings the
    /// price to zero; without it, such a row is left as it is.
    PerUnit { amount: i64, to_zero: bool },
    /// An amount off the whole set of touched rows: converted into a share of
    /// Σ(price × quantity) and applied to each unit as that share.
    PerSet(i64),
    /// Set the unit price, only if it is below the current one.
    SetPrice(i64),
    /// A percentage of the unit price on top.
    Markup(i64),
    /// An amount on top of each unit.
    MarkupUnit(i64),
}

/// A rule with its order and stop flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub action: Action,
    /// The largest discount per unit; `None` — no limit.
    pub limit: Option<i64>,
    /// Higher priority goes first; within one priority — lower sort.
    pub priority: i64,
    pub sort: i64,
    /// "Stop further rules": after this rule no rule of a lower order applies.
    pub last: bool,
}

/// A basket row as the rules see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub price: i64,
    pub quantity: Fixed,
}

fn div_round(n: i128, d: i128) -> i128 {
    if d == 0 {
        return 0;
    }
    let q = n / d;
    let r = n % d;
    if r.abs() * 2 >= d.abs() {
        q + if (n < 0) == (d < 0) { 1 } else { -1 }
    } else {
        q
    }
}

fn clamp_i64(v: i128) -> i64 {
    i64::try_from(v.clamp(i128::from(i64::MIN), i128::from(i64::MAX))).unwrap_or(0)
}

/// The discount (positive) or markup (negative) on one unit.
fn unit_change(action: Action, price: i64, set_share: Option<(i128, i128)>) -> Option<i64> {
    let p = i128::from(price);
    let change = match action {
        Action::Percent(pct) => div_round(p * i128::from(pct), 100 * i128::from(PERCENT)),
        Action::Markup(pct) => -div_round(p * i128::from(pct), 100 * i128::from(PERCENT)),
        Action::PerUnit { amount, to_zero } => {
            let a = i128::from(amount);
            if a > p {
                if to_zero {
                    p
                } else {
                    return None;
                }
            } else {
                a
            }
        }
        Action::PerSet(_) => {
            let (amount, total) = set_share?;
            div_round(p * amount, total).min(p)
        }
        Action::SetPrice(target) => {
            let t = i128::from(target);
            if t >= p || t < 0 {
                return None;
            }
            p - t
        }
        Action::MarkupUnit(amount) => -i128::from(amount),
    };
    Some(clamp_i64(change))
}

/// Applies one rule to the rows with `touched[i]`; returns the new prices.
pub fn apply(rule: &Rule, lines: &[Line], touched: &[bool]) -> Vec<i64> {
    let set_share = match rule.action {
        Action::PerSet(amount) => {
            let total: i128 = lines
                .iter()
                .zip(touched)
                .filter(|(_, t)| **t)
                .map(|(l, _)| div_round(i128::from(l.price) * i128::from(l.quantity.0), 10_000))
                .sum();
            (total > 0).then(|| (i128::from(amount).min(total), total))
        }
        _ => None,
    };
    lines
        .iter()
        .zip(touched)
        .map(|(line, t)| {
            if !*t {
                return line.price;
            }
            let Some(mut change) = unit_change(rule.action, line.price, set_share) else {
                return line.price;
            };
            if let Some(limit) = rule.limit {
                change = change.min(limit.max(0));
            }
            line.price.saturating_sub(change).max(0)
        })
        .collect()
}

/// Rules in the order they apply: priority descending, then sort ascending.
pub fn ordered(rules: &mut [(Rule, Vec<bool>)]) {
    rules.sort_by(|(a, _), (b, _)| b.priority.cmp(&a.priority).then(a.sort.cmp(&b.sort)));
}

/// Applies rules in order to the rows; a rule with [`Rule::last`] stops the
/// chain after itself. Returns the final unit prices and how many rules applied.
pub fn run(lines: &[Line], mut rules: Vec<(Rule, Vec<bool>)>) -> (Vec<i64>, usize) {
    ordered(&mut rules);
    let mut current: Vec<Line> = lines.to_vec();
    let mut applied = 0;
    for (rule, touched) in &rules {
        if !touched.iter().any(|t| *t) {
            continue;
        }
        let prices = apply(rule, &current, touched);
        for (line, price) in current.iter_mut().zip(prices) {
            line.price = price;
        }
        applied += 1;
        if rule.last {
            break;
        }
    }
    (current.iter().map(|l| l.price).collect(), applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(action: Action) -> Rule {
        Rule {
            action,
            limit: None,
            priority: 1,
            sort: 100,
            last: false,
        }
    }

    fn one(price: i64) -> Vec<Line> {
        vec![Line {
            price,
            quantity: Fixed::ONE,
        }]
    }

    #[test]
    fn percent_rounds_to_the_cent() {
        // 999 − 7% = 929.07.
        assert_eq!(
            apply(&rule(Action::Percent(7 * PERCENT)), &one(99_900), &[true]),
            [92_907]
        );
    }

    #[test]
    fn amount_per_unit_with_and_without_zero_floor() {
        let to_zero = rule(Action::PerUnit {
            amount: 50_000,
            to_zero: true,
        });
        let skip = rule(Action::PerUnit {
            amount: 50_000,
            to_zero: false,
        });
        // 300 − 500: 0 with the flag, unchanged without it.
        assert_eq!(apply(&to_zero, &one(30_000), &[true]), [0]);
        assert_eq!(apply(&skip, &one(30_000), &[true]), [30_000]);
    }

    #[test]
    fn amount_on_the_set_becomes_a_share() {
        // 1000 on {2 × 1500, 1 × 2000}: Σ 5000 → 20% → 1200 and 1600.
        let lines = [
            Line {
                price: 150_000,
                quantity: Fixed(20_000),
            },
            Line {
                price: 200_000,
                quantity: Fixed::ONE,
            },
        ];
        assert_eq!(
            apply(&rule(Action::PerSet(100_000)), &lines, &[true, true]),
            [120_000, 160_000]
        );
    }

    #[test]
    fn limit_caps_the_discount() {
        // 30% of 10 000 with a 2 000 limit → 8 000.
        let r = Rule {
            limit: Some(200_000),
            ..rule(Action::Percent(30 * PERCENT))
        };
        assert_eq!(apply(&r, &one(1_000_000), &[true]), [800_000]);
    }

    #[test]
    fn set_price_only_lowers_and_markup_raises() {
        assert_eq!(
            apply(&rule(Action::SetPrice(50_000)), &one(80_000), &[true]),
            [50_000]
        );
        assert_eq!(
            apply(&rule(Action::SetPrice(90_000)), &one(80_000), &[true]),
            [80_000]
        );
        assert_eq!(
            apply(&rule(Action::Markup(10 * PERCENT)), &one(80_000), &[true]),
            [88_000]
        );
        assert_eq!(
            apply(&rule(Action::MarkupUnit(500)), &one(80_000), &[true]),
            [80_500]
        );
    }

    #[test]
    fn order_and_stop_flag() {
        let first = Rule {
            priority: 5,
            last: true,
            ..rule(Action::Percent(10 * PERCENT))
        };
        let later = Rule {
            priority: 1,
            ..rule(Action::Percent(50 * PERCENT))
        };
        // Given in the wrong order; the higher priority goes first and stops the chain.
        let (prices, applied) = run(
            &one(100_000),
            vec![(later, vec![true]), (first, vec![true])],
        );
        assert_eq!((prices, applied), (vec![90_000], 1));
    }

    #[test]
    fn untouched_rows_keep_their_price() {
        let lines = [
            Line {
                price: 100_000,
                quantity: Fixed::ONE,
            },
            Line {
                price: 100_000,
                quantity: Fixed::ONE,
            },
        ];
        let (prices, _) = run(
            &lines,
            vec![(rule(Action::Percent(10 * PERCENT)), vec![false, true])],
        );
        assert_eq!(prices, [100_000, 90_000]);
    }
}
