//! Unit tests for `converter.rs` (localized numbers, math, percentages, units, currency).

use super::*;

#[test]
fn evaluates_math_percentages_units_and_currency() {
    assert_eq!(evaluate_quick_query("(2+3)*4^2").unwrap().copy_value, "80");
    assert_eq!(evaluate_quick_query("sqrt(81)").unwrap().copy_value, "9");
    assert_eq!(evaluate_quick_query("15% de 200").unwrap().copy_value, "30");
    assert_eq!(evaluate_quick_query("100 c a f").unwrap().headline, "212 °F");
    assert_eq!(evaluate_quick_query("5 km en m").unwrap().headline, "5000 m");
    assert!(evaluate_quick_query("100 usd a mxn").unwrap().headline.contains("MXN"));
    assert_eq!(evaluate_quick_query("1,000 usd a mxn").unwrap().copy_value, "20150.00");
    assert_eq!(evaluate_quick_query("1,5 km en m").unwrap().headline, "1500 m");
    assert_eq!(evaluate_quick_query("1,234.50 usd a usd").unwrap().copy_value, "1234.50");
    assert_eq!(evaluate_quick_query("-2^2").unwrap().copy_value, "-4");
    assert_eq!(evaluate_quick_query("(-2)^2").unwrap().copy_value, "4");
    assert_eq!(evaluate_quick_query("2^-2").unwrap().copy_value, "0.25");
    assert_eq!(evaluate_quick_query("-100,000 + 1").unwrap().copy_value, "-99999");
    assert!(evaluate_quick_query("100 DÓLARES a mxn").unwrap().headline.contains("MXN"));
    assert!(evaluate_quick_query("1e308 usd a cop").is_none());
    assert!(evaluate_quick_query("hola mundo").is_none());
    let deep = format!("{}1{}", "(".repeat(80), ")".repeat(80));
    assert!(evaluate_quick_query(&deep).is_none());
}
