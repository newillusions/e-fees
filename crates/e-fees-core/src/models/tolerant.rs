//! Tolerant numeric reads for SurrealDB rows.
//!
//! `f64` implements `SurrealValue` strictly: a stored `int` (or `decimal`)
//! where the Rust struct declares `f64` fails the whole conversion. Rows can
//! legitimately carry ints (hand-written SurrealQL, JSON writers that emit
//! `1` rather than `1.0`), and one such row used to turn a list endpoint into
//! an HTTP 500. `from_value_tolerant` walks the value alongside the target
//! type's `kind_of()` and widens int/decimal to float wherever the type asks
//! for a float, for every struct and field at once, then runs the normal
//! (derived) conversion. Fields typed as int are untouched.

use surrealdb_types::{Error, Kind, KindLiteral, Number, SurrealValue, Value};

fn to_float(n: &Number) -> Option<f64> {
    match n {
        Number::Float(f) => Some(*f),
        Number::Int(i) => Some(*i as f64),
        Number::Decimal(d) => d.to_string().parse::<f64>().ok(),
        // SurrealDB 4 adds sized numbers (i8..u64, f16, f32, bigdecimal); the SDK widens them.
        other => other.to_f64(),
    }
}

/// Does the kind accept an int/decimal as-is (so it must not be widened)?
fn accepts_non_float(kind: &Kind) -> bool {
    match kind {
        Kind::Any | Kind::Int | Kind::Number | Kind::Decimal => true,
        Kind::Either(alts) => alts.iter().any(accepts_non_float),
        _ => false,
    }
}

fn wants_float(kind: &Kind) -> bool {
    match kind {
        Kind::Float => true,
        Kind::Either(alts) => alts.iter().any(wants_float) && !accepts_non_float(kind),
        _ => false,
    }
}

/// Widen numbers in `value` to float wherever `kind` asks for a float.
pub fn coerce_numbers(value: Value, kind: &Kind) -> Value {
    match value {
        Value::Number(ref n) if wants_float(kind) => match to_float(n) {
            Some(f) => Value::Number(Number::Float(f)),
            None => value,
        },
        Value::Array(arr) => {
            let item_kinds = array_item_kinds(kind);
            if item_kinds.is_empty() {
                return Value::Array(arr);
            }
            let items: Vec<Value> = Vec::from(arr)
                .into_iter()
                .map(|v| coerce_numbers(v, &item_kinds[0]))
                .collect();
            Value::Array(items.into())
        }
        Value::Object(obj) => {
            let fields = object_field_kinds(kind);
            let Some(fields) = fields else {
                return Value::Object(obj);
            };
            let mut out = std::collections::BTreeMap::new();
            for (k, v) in obj.into_inner() {
                let v = match fields.get(&k) {
                    Some(fk) => coerce_numbers(v, fk),
                    None => v,
                };
                out.insert(k, v);
            }
            Value::Object(out.into())
        }
        other => other,
    }
}

fn array_item_kinds(kind: &Kind) -> Vec<Kind> {
    match kind {
        Kind::Array(inner, _) | Kind::Set(inner, _) => vec![(**inner).clone()],
        Kind::Either(alts) => alts.iter().flat_map(array_item_kinds).take(1).collect(),
        _ => Vec::new(),
    }
}

fn object_field_kinds(kind: &Kind) -> Option<std::collections::BTreeMap<String, Kind>> {
    match kind {
        Kind::Literal(KindLiteral::Object(map)) => Some(map.clone()),
        Kind::Either(alts) => alts.iter().find_map(object_field_kinds),
        _ => None,
    }
}

/// `T::from_value` after widening ints/decimals to floats where `T` wants floats.
pub fn from_value_tolerant<T: SurrealValue>(value: Value) -> Result<T, Error> {
    let coerced = coerce_numbers(value, &T::kind_of());
    T::from_value(coerced)
}

/// Convert every row with [`from_value_tolerant`]; the first row that still
/// fails is an error. For readers (desktop app) that must not drop rows.
pub fn tolerant_vec<T: SurrealValue>(rows: Vec<Value>) -> Result<Vec<T>, Error> {
    rows.into_iter().map(from_value_tolerant::<T>).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Fee, PostContractItem};
    use std::collections::BTreeMap;

    fn obj(pairs: Vec<(&str, Value)>) -> Value {
        let m: BTreeMap<String, Value> =
            pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        Value::Object(m.into())
    }

    fn int(i: i64) -> Value {
        Value::Number(Number::Int(i))
    }

    fn item(quantity: Value, rate: Value, amount: Value) -> Value {
        obj(vec![
            ("id", Value::String("i1".into())),
            ("stage_id", Value::String("s1".into())),
            ("description", Value::String("d".into())),
            ("quantity", quantity),
            ("unit", Value::String("hr".into())),
            ("rate", rate),
            ("amount", amount),
        ])
    }

    #[test]
    fn strict_f64_rejects_int_but_tolerant_accepts() {
        let v = item(int(2), int(100), int(200));
        assert!(PostContractItem::from_value(v.clone()).is_err());
        let it: PostContractItem = from_value_tolerant(v).unwrap();
        assert_eq!((it.quantity, it.rate, it.amount), (2.0, 100.0, 200.0));
    }

    #[test]
    fn sized_numbers_widen_to_float() {
        // SurrealDB 4 sized numbers must widen like int/decimal where a float is wanted.
        for n in [
            Number::I32(1),
            Number::U8(1),
            Number::U64(1),
            Number::F32(1.0),
        ] {
            assert_eq!(to_float(&n), Some(1.0));
        }
    }

    #[test]
    fn float_values_pass_through() {
        let f = |x: f64| Value::Number(Number::Float(x));
        let it: PostContractItem = from_value_tolerant(item(f(1.5), f(10.0), f(15.0))).unwrap();
        assert_eq!(it.amount, 15.0);
    }

    #[test]
    fn int_typed_fields_stay_int() {
        // Revision.revision_number is i64: must not be widened to float.
        let rev = obj(vec![
            ("revision_number", int(3)),
            ("revision_date", Value::String("2026-01-01".into())),
            ("author_email", Value::String("a@b".into())),
            ("author_name", Value::String("a".into())),
            ("notes", Value::String("".into())),
        ]);
        let r: crate::models::Revision = from_value_tolerant(rev).unwrap();
        assert_eq!(r.revision_number, 3);
    }

    #[test]
    fn nested_optional_array_in_fee_kind_is_widened() {
        // Walk the Fee kind itself: post_contract_items (option<array<object>>) amounts widen.
        let kind = Fee::kind_of();
        let row = obj(vec![(
            "post_contract_items",
            Value::Array(vec![item(int(1), int(5), int(5))].into()),
        )]);
        let out = coerce_numbers(row, &kind);
        let Value::Object(o) = out else {
            panic!("object")
        };
        let Value::Array(a) = o.get("post_contract_items").unwrap().clone() else {
            panic!("array")
        };
        let Value::Object(first) = a[0].clone() else {
            panic!("object")
        };
        assert!(matches!(first.get("amount"), Some(Value::Number(Number::Float(f))) if *f == 5.0));
    }

    #[test]
    fn tolerant_vec_reads_int_valued_rows_and_errors_on_malformed() {
        let ok: Vec<PostContractItem> = tolerant_vec(vec![
            item(int(1), int(2), int(2)),
            item(Value::Number(Number::Float(1.5)), int(2), int(3)),
        ])
        .unwrap();
        assert_eq!(ok.len(), 2);
        let bad: Result<Vec<PostContractItem>, _> =
            tolerant_vec(vec![obj(vec![("id", Value::String("x".into()))])]);
        assert!(bad.is_err());
    }

    fn item_with_optional(optional: Option<bool>) -> Value {
        let f = |x: f64| Value::Number(Number::Float(x));
        let mut pairs = vec![
            ("id", Value::String("i1".into())),
            ("stage_id", Value::String("s1".into())),
            ("description", Value::String("d".into())),
            ("quantity", f(1.0)),
            ("unit", Value::String("hr".into())),
            ("rate", f(10.0)),
            ("amount", f(10.0)),
        ];
        if let Some(o) = optional {
            pairs.push(("optional", Value::Bool(o)));
        }
        obj(pairs)
    }

    #[test]
    fn optional_flag_missing_on_legacy_record_defaults_false() {
        // Legacy stored item: no `optional` key. The derived SurrealValue
        // conversion (not just serde) must default it to false.
        let it: PostContractItem = from_value_tolerant(item_with_optional(None)).unwrap();
        assert!(!it.optional);
    }

    #[test]
    fn optional_flag_true_round_trips_through_surreal_value() {
        let it: PostContractItem = from_value_tolerant(item_with_optional(Some(true))).unwrap();
        assert!(it.optional);
        let again: PostContractItem = from_value_tolerant(it.into_value()).unwrap();
        assert!(again.optional);
    }
}
