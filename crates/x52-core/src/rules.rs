// SPDX-License-Identifier: BSD-3-Clause
//!
//! Small expression language for LED rules.
//!
//! Deliberately not a scripting engine: numbers, named telemetry values,
//! arithmetic, comparisons and boolean logic. No strings, no calls, no I/O, so a
//! profile can never execute anything.
//!
//! ```text
//! gear < 0.05
//! alt > 1500 and gear == 1
//! (g > 7 or g < -3) and alt < 3000
//! ```

use std::collections::BTreeMap;

use crate::protocol::{Led, LedColor};

pub type TelemetryValues = BTreeMap<String, f64>;

#[derive(Debug, Clone, PartialEq)]
pub struct TelemetryRule {
    pub name: String,
    pub condition: String,
    pub led: Led,
    pub color: LedColor,
    pub enabled: bool,
}

impl TelemetryRule {
    pub fn new(condition: &str, led: Led, color: LedColor) -> Self {
        Self {
            name: String::new(),
            condition: condition.to_string(),
            led,
            color,
            enabled: true,
        }
    }
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    vars: &'a TelemetryValues,
    pos: usize,
    error: String,
}

const NAN: f64 = f64::NAN;

impl<'a> Parser<'a> {
    fn new(src: &'a str, vars: &'a TelemetryValues) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            vars,
            pos: 0,
            error: String::new(),
        }
    }

    fn skip(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek_is(&mut self, token: &str) -> bool {
        self.skip();
        self.src[self.pos..].starts_with(token)
    }

    fn accept(&mut self, token: &str) -> bool {
        if self.peek_is(token) {
            self.pos += token.len();
            true
        } else {
            false
        }
    }

    fn eof(&mut self) -> bool {
        self.skip();
        self.pos >= self.bytes.len()
    }

    fn parse_or(&mut self) -> f64 {
        let mut left = self.parse_and();
        loop {
            if self.accept("||") || self.accept("or") {
                let right = self.parse_and();
                left = if left != 0.0 || right != 0.0 {
                    1.0
                } else {
                    0.0
                };
            } else {
                return left;
            }
        }
    }

    fn parse_and(&mut self) -> f64 {
        let mut left = self.parse_not();
        loop {
            if self.accept("&&") || self.accept("and") {
                let right = self.parse_not();
                left = if left != 0.0 && right != 0.0 {
                    1.0
                } else {
                    0.0
                };
            } else {
                return left;
            }
        }
    }

    fn parse_not(&mut self) -> f64 {
        if self.accept("!") || self.accept("not") {
            let v = self.parse_not();
            return if v == 0.0 { 1.0 } else { 0.0 };
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> f64 {
        let left = self.parse_sum();
        const OPS: [(&str, u8); 6] = [
            ("<=", 0),
            (">=", 1),
            ("==", 2),
            ("!=", 3),
            ("<", 4),
            (">", 5),
        ];
        for (text, kind) in OPS {
            if self.accept(text) {
                let right = self.parse_sum();
                if left.is_nan() || right.is_nan() {
                    return 0.0;
                }
                let r = match kind {
                    0 => left <= right,
                    1 => left >= right,
                    2 => left == right,
                    3 => left != right,
                    4 => left < right,
                    _ => left > right,
                };
                return if r { 1.0 } else { 0.0 };
            }
        }
        left
    }

    fn parse_sum(&mut self) -> f64 {
        let mut left = self.parse_term();
        loop {
            if self.accept("+") {
                left += self.parse_term();
            } else if self.accept("-") {
                left -= self.parse_term();
            } else {
                return left;
            }
        }
    }

    fn parse_term(&mut self) -> f64 {
        let mut left = self.parse_factor();
        loop {
            if self.accept("*") {
                left *= self.parse_factor();
            } else if self.accept("/") {
                let d = self.parse_factor();
                left = if d == 0.0 { NAN } else { left / d };
            } else {
                return left;
            }
        }
    }

    fn parse_factor(&mut self) -> f64 {
        self.skip();
        if self.pos >= self.bytes.len() {
            self.error = "unexpected end of expression".to_string();
            return NAN;
        }
        if self.accept("(") {
            let v = self.parse_or();
            if !self.accept(")") {
                self.error = "missing ')'".to_string();
            }
            return v;
        }
        if self.accept("-") {
            return -self.parse_factor();
        }
        let c = self.bytes[self.pos];
        if c.is_ascii_digit() || c == b'.' {
            let start = self.pos;
            let mut i = start;
            while i < self.bytes.len() {
                let b = self.bytes[i];
                let exponent_sign = (b == b'+' || b == b'-')
                    && i > start
                    && matches!(self.bytes[i - 1], b'e' | b'E');
                if b.is_ascii_digit() || b == b'.' || b == b'e' || b == b'E' || exponent_sign {
                    i += 1;
                } else {
                    break;
                }
            }
            let text = self.src[start..i].to_string();
            self.pos = i;
            return text.parse::<f64>().unwrap_or(NAN);
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b.is_ascii_alphanumeric() || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            let name = self.src[start..self.pos].to_ascii_lowercase();
            return match self.vars.get(&name) {
                Some(v) => *v,
                None => NAN,
            };
        }
        self.error = format!("unexpected character '{}'", c as char);
        self.pos += 1;
        NAN
    }
}

/// Evaluates a condition. Missing values make a comparison false rather than an
/// error, matching the Linux implementation.
pub fn evaluate_condition(expression: &str, values: &TelemetryValues) -> Result<bool, String> {
    if expression.trim().is_empty() {
        return Err("empty condition".to_string());
    }
    let mut p = Parser::new(expression, values);
    let v = p.parse_or();
    if !p.error.is_empty() {
        return Err(p.error);
    }
    if !p.eof() {
        return Err("trailing characters in condition".to_string());
    }
    Ok(v.is_finite() && v != 0.0)
}

/// Result of evaluating a rule list: which LED ends up in which colour. Later
/// rules win, so a list reads top to bottom like a priority stack.
pub fn evaluate_rules(
    rules: &[TelemetryRule],
    values: &TelemetryValues,
) -> BTreeMap<Led, LedColor> {
    let mut out = BTreeMap::new();
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        if let Ok(true) = evaluate_condition(&rule.condition, values) {
            out.insert(rule.led, rule.color);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vals(pairs: &[(&str, f64)]) -> TelemetryValues {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    #[test]
    fn simple_comparisons() {
        let v = vals(&[("gear", 0.0), ("alt", 2000.0)]);
        assert!(evaluate_condition("gear < 0.05", &v).unwrap());
        assert!(evaluate_condition("alt > 1500 and gear == 0", &v).unwrap());
        assert!(!evaluate_condition("alt > 5000", &v).unwrap());
    }

    #[test]
    fn precedence_and_parentheses() {
        let v = vals(&[("g", 8.0), ("alt", 1000.0)]);
        assert!(evaluate_condition("g > 7 or g < -3 and alt < 3000", &v).unwrap());
        assert!(evaluate_condition("(g > 7 or g < -3) and alt < 3000", &v).unwrap());
        assert!(!evaluate_condition("(g > 7 or g < -3) and alt > 3000", &v).unwrap());
    }

    #[test]
    fn arithmetic_and_unary_minus() {
        let v = vals(&[("a", 3.0), ("b", 4.0)]);
        assert!(evaluate_condition("a * b == 12", &v).unwrap());
        assert!(evaluate_condition("a - b == -1", &v).unwrap());
        assert!(evaluate_condition("b / a > 1.3", &v).unwrap());
        assert!(!evaluate_condition("b / 0 == 0", &v).unwrap());
    }

    #[test]
    fn missing_values_are_false_not_errors() {
        let v = vals(&[("alt", 100.0)]);
        assert!(!evaluate_condition("nosuch > 1", &v).unwrap());
        assert!(!evaluate_condition("alt > nosuch", &v).unwrap());
    }

    #[test]
    fn syntax_errors_are_reported() {
        let v = vals(&[]);
        assert!(evaluate_condition("", &v).is_err());
        assert!(evaluate_condition("alt >", &v).is_err());
        assert!(evaluate_condition("(alt > 1", &v).is_err());
        assert!(evaluate_condition("1 +", &v).is_err());
        assert!(evaluate_condition("alt > 1 extra", &v).is_err());
    }

    #[test]
    fn rules_stack_with_last_match_winning() {
        let v = vals(&[("alt", 500.0), ("gear", 1.0)]);
        let rules = vec![
            TelemetryRule::new("alt < 1000", Led::T1, LedColor::Red),
            TelemetryRule::new("gear == 1", Led::T1, LedColor::Green),
            TelemetryRule::new("alt > 9999", Led::Fire, LedColor::Amber),
        ];
        let out = evaluate_rules(&rules, &v);
        assert_eq!(out.get(&Led::T1), Some(&LedColor::Green));
        assert_eq!(out.get(&Led::Fire), None);
    }

    #[test]
    fn disabled_rules_are_skipped() {
        let v = vals(&[("alt", 500.0)]);
        let mut rule = TelemetryRule::new("alt < 1000", Led::T1, LedColor::Red);
        rule.enabled = false;
        assert!(evaluate_rules(&[rule], &v).is_empty());
    }
}
