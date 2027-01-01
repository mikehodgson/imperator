//! Privilege, class, key, and Maximus ACS evaluation.

/// A Maximus access class used to resolve symbolic class names in ACS expressions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessClass {
    /// Class abbreviation used by `Access <name>`.
    pub name: String,
    /// Optional aliases accepted in ACS expressions.
    pub aliases: Vec<String>,
    /// Numeric privilege level.
    pub level: u16,
}

/// The user values consulted by the ACS evaluator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessContext {
    /// Current effective privilege.
    pub privilege: u16,
    /// Original privilege, used by ACS prefixed with `@`.
    pub real_privilege: u16,
    /// Thirty-two Maximus keys: bits 0–7 are `1`–`8`, bits 8–31 are `A`–`X`.
    pub keys: u32,
    /// User's real name.
    pub name: String,
    /// User's alias.
    pub alias: String,
}

/// An invalid ACS expression or unresolved privilege class.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccessError {
    /// Syntax is invalid.
    #[error("invalid ACS expression `{0}`")]
    Invalid(String),
    /// A named class does not exist in the supplied class list.
    #[error("unknown access class `{0}`")]
    UnknownClass(String),
}

/// Evaluates Maximus access strings using the configured class table.
#[derive(Debug, Clone, Default)]
pub struct AccessEvaluator {
    classes: Vec<AccessClass>,
}

impl AccessEvaluator {
    /// Creates an evaluator from classes parsed from `access.ctl`.
    #[must_use]
    pub const fn new(classes: Vec<AccessClass>) -> Self {
        Self { classes }
    }

    /// Evaluates a Maximus ACS expression.
    ///
    /// Commas and ampersands combine terms with AND; `|` combines them with
    /// OR. Evaluation is left-to-right, matching Maximus's short-circuit rules.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::Invalid`] for malformed expressions and
    /// [`AccessError::UnknownClass`] for unresolved class names.
    pub fn evaluate(&self, expression: &str, context: &AccessContext) -> Result<bool, AccessError> {
        let expression = expression.trim();
        if expression.is_empty() {
            return Ok(true);
        }
        let mut terms = Vec::new();
        let mut start = 0;
        let mut operators = Vec::new();
        for (index, character) in expression.char_indices() {
            if matches!(character, ',' | '&' | '|') {
                terms.push(expression[start..index].trim());
                operators.push(character);
                start = index + character.len_utf8();
            }
        }
        terms.push(expression[start..].trim());
        if terms.iter().any(|term| term.is_empty()) {
            return Err(AccessError::Invalid(expression.to_owned()));
        }

        let mut result = self.evaluate_term(terms[0], Some(context))?;
        for (&operator, &term) in operators.iter().zip(&terms[1..]) {
            if (operator == '|' && result) || (operator != '|' && !result) {
                return Ok(result);
            }
            let next = self.evaluate_term(term, Some(context))?;
            result = next;
        }
        Ok(result)
    }

    /// Validates every ACS term, even those a caller could short-circuit.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid syntax, keys or unresolved class names.
    pub fn validate(&self, expression: &str) -> Result<(), AccessError> {
        if !expression.trim().is_empty() {
            for term in expression.split([',', '&', '|']) {
                self.evaluate_term(term, None)?;
            }
        }
        Ok(())
    }

    fn evaluate_term(
        &self,
        expression: &str,
        context: Option<&AccessContext>,
    ) -> Result<bool, AccessError> {
        let term = expression.trim();
        if term.is_empty() {
            return Err(AccessError::Invalid(expression.to_owned()));
        }

        let (privilege_expression, key_expression) = match term.split_once('/') {
            Some((privilege, keys)) if !keys.contains('/') => (privilege, Some(keys)),
            Some(_) => return Err(AccessError::Invalid(expression.to_owned())),
            None => (term, None),
        };
        let name_comparison = privilege_expression.split_once('=').filter(|(field, _)| {
            matches!(field.trim().to_ascii_lowercase().as_str(), "name" | "alias")
        });
        let mut allowed = if privilege_expression.is_empty() {
            true
        } else if let Some((field, expected)) = name_comparison {
            let field = field.trim().to_ascii_lowercase();
            let expected = expected.replace('_', " ");
            context.is_none_or(|context| match field.as_str() {
                "name" => context.name.eq_ignore_ascii_case(&expected),
                "alias" => context.alias.eq_ignore_ascii_case(&expected),
                _ => unreachable!("name_comparison only matches supported fields"),
            })
        } else {
            let (operator, target) = parse_comparison(privilege_expression);
            if target.is_empty() {
                return Err(AccessError::Invalid(expression.to_owned()));
            }
            let target = self.resolve_level(target)?;
            context.is_none_or(|context| {
                let actual = if operator.uses_real_privilege {
                    context.real_privilege
                } else {
                    context.privilege
                };
                operator.compare(actual, target)
            })
        };

        if allowed && let Some(keys) = key_expression {
            allowed = evaluate_keys(keys, context.map_or(0, |context| context.keys))
                .ok_or_else(|| AccessError::Invalid(expression.to_owned()))?;
        }
        Ok(allowed)
    }

    /// Resolves a numeric privilege or configured class name.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid number or unknown class.
    pub fn resolve_level(&self, value: &str) -> Result<u16, AccessError> {
        if value.starts_with('-') || value.bytes().all(|byte| byte.is_ascii_digit()) {
            return value
                .parse::<i32>()
                .ok()
                .and_then(|level| u16::try_from(level.rem_euclid(i32::from(u16::MAX) + 1)).ok())
                .ok_or_else(|| AccessError::Invalid(value.to_owned()));
        }
        self.classes
            .iter()
            .find(|class| {
                class.name.eq_ignore_ascii_case(value)
                    || class
                        .aliases
                        .iter()
                        .any(|alias| alias.eq_ignore_ascii_case(value))
            })
            .map(|class| class.level)
            .ok_or_else(|| AccessError::UnknownClass(value.to_owned()))
    }
}

#[derive(Debug, Clone, Copy)]
struct Comparison {
    op: CompareOp,
    uses_real_privilege: bool,
}

impl Comparison {
    fn compare(self, actual: u16, expected: u16) -> bool {
        match self.op {
            CompareOp::AtLeast => actual >= expected,
            CompareOp::AtMost => actual <= expected,
            CompareOp::Greater => actual > expected,
            CompareOp::Less => actual < expected,
            CompareOp::Equal => actual == expected,
            CompareOp::NotEqual => actual != expected,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum CompareOp {
    AtLeast,
    AtMost,
    Greater,
    Less,
    Equal,
    NotEqual,
}

fn parse_comparison(expression: &str) -> (Comparison, &str) {
    let (op, target) = if let Some(value) = expression.strip_prefix(">=") {
        (CompareOp::AtLeast, value)
    } else if let Some(value) = expression.strip_prefix("<=") {
        (CompareOp::AtMost, value)
    } else if let Some(value) = expression.strip_prefix("<>") {
        (CompareOp::NotEqual, value)
    } else if let Some(value) = expression.strip_prefix("!=") {
        (CompareOp::NotEqual, value)
    } else if let Some(value) = expression.strip_prefix("==") {
        (CompareOp::Equal, value)
    } else if let Some(value) = expression.strip_prefix('>') {
        (CompareOp::Greater, value)
    } else if let Some(value) = expression.strip_prefix('<') {
        (CompareOp::Less, value)
    } else if let Some(value) = expression.strip_prefix('=') {
        (CompareOp::Equal, value)
    } else if let Some(value) = expression.strip_prefix('!') {
        (CompareOp::NotEqual, value)
    } else {
        (CompareOp::AtLeast, expression)
    };
    let (uses_real_privilege, target) = target
        .strip_prefix('@')
        .map_or((false, target), |rest| (true, rest));
    (
        Comparison {
            op,
            uses_real_privilege,
        },
        target,
    )
}

fn evaluate_keys(expression: &str, user_keys: u32) -> Option<bool> {
    let mut required = 0_u32;
    let mut forbidden = 0_u32;
    let mut chars = expression.chars().peekable();
    while let Some(character) = chars.next() {
        let is_forbidden = character == '!';
        let key = if is_forbidden {
            chars.next()?
        } else {
            character
        };
        let bit = match key.to_ascii_uppercase() {
            '1'..='8' => u32::from(key as u8 - b'1'),
            'A'..='X' => u32::from(key.to_ascii_uppercase() as u8 - b'A') + 8,
            _ => return None,
        };
        if is_forbidden {
            forbidden |= 1_u32 << bit;
        } else {
            required |= 1_u32 << bit;
        }
    }
    Some(user_keys & required == required && user_keys & forbidden == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evaluator() -> AccessEvaluator {
        AccessEvaluator::new(vec![
            AccessClass {
                name: "Normal".to_owned(),
                aliases: vec!["N".to_owned()],
                level: 30,
            },
            AccessClass {
                name: "Sysop".to_owned(),
                aliases: vec!["S".to_owned()],
                level: 100,
            },
        ])
    }

    fn context() -> AccessContext {
        AccessContext {
            privilege: 30,
            real_privilege: 100,
            keys: (1 << 0) | (1 << 8) | (1 << 31),
            name: "Jane Example".to_owned(),
            alias: "Jane".to_owned(),
        }
    }

    #[test]
    fn evaluates_privilege_comparisons_and_class_names() {
        let evaluator = evaluator();
        let context = context();
        assert!(evaluator.evaluate("Normal", &context).unwrap());
        assert!(evaluator.evaluate(">=30", &context).unwrap());
        assert!(evaluator.evaluate("<=Normal", &context).unwrap());
        assert!(!evaluator.evaluate(">Normal", &context).unwrap());
        assert!(evaluator.evaluate("=@Sysop", &context).unwrap());
        assert!(evaluator.evaluate("<>Sysop", &context).unwrap());
    }

    #[test]
    fn evaluates_positive_negative_and_named_keys() {
        let evaluator = evaluator();
        let context = context();
        assert!(evaluator.evaluate("/1A", &context).unwrap());
        assert!(!evaluator.evaluate("/1B", &context).unwrap());
        assert!(evaluator.evaluate("/1!B", &context).unwrap());
        assert!(evaluator.evaluate("/X", &context).unwrap());
        assert!(evaluator.evaluate("/!B", &context).unwrap());
    }

    #[test]
    fn evaluates_names_boolean_composition_and_negation() {
        let evaluator = evaluator();
        let context = context();
        assert!(evaluator.evaluate("name=Jane_Example", &context).unwrap());
        assert!(evaluator.evaluate("alias=jane|Sysop", &context).unwrap());
        assert!(evaluator.evaluate("!Sysop", &context).unwrap());
        let elevated = AccessContext {
            privilege: 100,
            ..context.clone()
        };
        assert!(evaluator.evaluate("!Normal", &elevated).unwrap());
        assert!(!evaluator.evaluate("!=Normal", &context).unwrap());
        assert!(!evaluator.evaluate("Normal&/B", &context).unwrap());
    }

    #[test]
    fn boolean_connectors_short_circuit_in_v3_order() {
        let evaluator = evaluator();
        let context = context();
        assert!(evaluator.evaluate("Normal|MissingClass", &context).unwrap());
        assert!(!evaluator.evaluate("=0&MissingClass", &context).unwrap());
        assert!(evaluator.validate("Normal|MissingClass").is_err());
        assert!(evaluator.validate("=0&Normal/9").is_err());
    }

    #[test]
    fn rejects_unknown_classes_malformed_keys_and_empty_terms() {
        let evaluator = evaluator();
        let context = context();
        assert!(matches!(
            evaluator.evaluate("NotAClass", &context),
            Err(AccessError::UnknownClass(_))
        ));
        assert!(evaluator.evaluate("/9", &context).is_err());
        assert!(evaluator.evaluate("Normal,,Sysop", &context).is_err());
    }
}
