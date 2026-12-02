//! "The lab in brief": a few sentences summarizing every market, written by
//! fixed rules like the home page's summary. Descriptive only; covered by
//! the forbidden-words test.

use super::regime_study::RegimeStudy;
use super::{AssetResults, RuleKind, RuleResult};
use crate::format::{format_number, format_percent};
use crate::regime::Regime;

fn sharpe(rule: &RuleResult) -> Option<f64> {
    rule.summary.sharpe.map(|s| s.annualized)
}

fn benchmark(asset: &AssetResults) -> Option<&RuleResult> {
    asset.rules.iter().find(|r| r.kind == RuleKind::Benchmark)
}

/// The summary, most general first.
pub fn brief(assets: &[AssetResults], study: Option<&RegimeStudy>) -> Vec<String> {
    let n = assets.len();
    let mut out = Vec::new();
    if n == 0 {
        return out;
    }
    let of_n = |k: usize| format!("{k} of {n}");

    // 1. How often staying invested had the highest CAGR.
    let rules = assets[0].rules.len();
    let invested_top = assets
        .iter()
        .filter(|a| {
            let best = a
                .rules
                .iter()
                .filter_map(|r| Some((r, r.summary.cagr?)))
                .max_by(|x, y| x.1.total_cmp(&y.1));
            best.is_some_and(|(r, _)| r.kind == RuleKind::Benchmark)
        })
        .count();
    out.push(format!(
        "On {} markets, always invested had the highest yearly return (CAGR) of all {rules} rules, after trading costs.",
        of_n(invested_top)
    ));

    // 2. The rule that most often had a better Sharpe ratio than always invested.
    let names: Vec<String> = assets[0].strategies().map(|r| r.name.clone()).collect();
    let tally = |name: &str| {
        let mut sharper = 0;
        let mut shallower = 0;
        for a in assets {
            let (Some(rule), Some(bench)) = (a.strategies().find(|r| r.name == name), benchmark(a))
            else {
                continue;
            };
            if let (Some(x), Some(y)) = (sharpe(rule), sharpe(bench))
                && x > y
            {
                sharper += 1;
            }
            if rule.summary.max_drawdown > bench.summary.max_drawdown {
                shallower += 1;
            }
        }
        (sharper, shallower)
    };
    if let Some((name, (sharper, shallower))) = names
        .iter()
        .map(|name| (name, tally(name)))
        .max_by_key(|(_, (sharper, _))| *sharper)
    {
        out.push(format!(
            "The rule that most often had a higher Sharpe ratio than always invested was the {name}, on {} markets; its worst fall was smaller on {} of them.",
            of_n(sharper),
            shallower
        ));
    }

    // 3. Overfitting: picking the best variant with the past.
    let walk: Vec<(f64, f64)> = assets
        .iter()
        .filter_map(|a| {
            let w = a.overfitting.as_ref()?.walk_forward.as_ref()?;
            Some((w.sharpe?, w.benchmark_sharpe?))
        })
        .collect();
    if let Some(variants) = assets
        .iter()
        .find_map(|a| a.overfitting.as_ref().map(|o| o.variants))
        && !walk.is_empty()
    {
        let short = walk.iter().filter(|(w, b)| w < b).count();
        out.push(format!(
            "Picking the best of {variants} rule variants every January, using only the past, ended with a lower Sharpe ratio than always invested on {short} of {} markets.",
            walk.len()
        ));
    }

    // 4. Monte Carlo: markets where every rule trailed in most histories.
    let simulated: Vec<&AssetResults> = assets
        .iter()
        .filter(|a| {
            a.strategies()
                .any(|r| r.montecarlo.as_ref().is_some_and(|m| m.bootstrap.is_some()))
        })
        .collect();
    if !simulated.is_empty() {
        let trailing = simulated
            .iter()
            .filter(|a| {
                a.strategies().all(|r| {
                    r.montecarlo
                        .as_ref()
                        .and_then(|m| m.bootstrap.as_ref())
                        .is_none_or(|b| b.beats_cagr < 0.5)
                })
            })
            .count();
        let scenarios = simulated
            .iter()
            .flat_map(|a| a.strategies())
            .find_map(|r| {
                r.montecarlo
                    .as_ref()?
                    .bootstrap
                    .as_ref()
                    .map(|b| b.scenarios)
            })
            .unwrap_or(0);
        out.push(format!(
            "In {} alternative histories per rule, built from blocks of real days, every rule trailed always invested in most of them on {trailing} of {} markets.",
            format_number(scenarios as f64, 0),
            simulated.len()
        ));
    }

    // 5. The thermometer's own regime.
    if let Some(study) = study {
        let row = |r: Regime| study.rows.iter().find(|x| x.regime == Some(r));
        if let (Some(calm), Some(stressed)) = (row(Regime::Calm), row(Regime::Stressed)) {
            let overlap = calm.low <= stressed.high && stressed.low <= calm.high;
            out.push(format!(
                "After Stressed days, the {}'s volatility over the next month averaged {}, against {} after Calm days; {}",
                study.market,
                format_percent(stressed.next_volatility, 0),
                format_percent(calm.next_volatility, 0),
                if overlap {
                    "average returns could not be told apart."
                } else {
                    "average returns also differed."
                }
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab::{compare, strategies, tests::sample_asset};

    #[test]
    fn sentences_from_a_sample_market() {
        let market = sample_asset();
        let mut results = vec![compare(&market, &strategies::catalogue()).unwrap().unwrap()];
        crate::lab::montecarlo::simulate_all(std::slice::from_ref(&market), &mut results, 20, 10);
        let text = brief(&results, None);
        assert_eq!(text.len(), 3, "{text:?}");
        assert!(text[0].starts_with("On ") && text[0].contains("of 1 markets"));
        assert!(text[1].contains("higher Sharpe ratio"));
        assert!(text[2].contains("20 alternative histories"));
        for sentence in &text {
            assert_eq!(crate::summary::find_forbidden(sentence), None, "{sentence}");
        }
        assert!(brief(&[], None).is_empty());
    }
}
