const DIFFERENCE_SOURCE: &str = include_str!("../../src/builtins/temporal_difference.rs");
const DATE_SOURCE: &str =
    include_str!("../../src/builtins/temporal_plain_date_methods/difference.rs");
const DATE_TIME_SOURCE: &str =
    include_str!("../../src/builtins/temporal_plain_date_time_methods.rs");
const TIME_SOURCE: &str = include_str!("../../src/builtins/temporal_plain_time_methods.rs");
const YEAR_MONTH_SOURCE: &str =
    include_str!("../../src/builtins/temporal_plain_year_month_methods/difference.rs");
const STANDARD_SOURCE: &str = include_str!("../../src/builtins/standard.rs");

fn bounded<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    source
        .split_once(start)
        .unwrap_or_else(|| panic!("missing start marker `{start}`"))
        .1
        .split_once(end)
        .unwrap_or_else(|| panic!("missing end marker `{end}` after `{start}`"))
        .0
}

#[test]
fn temporal_plain_difference_operation_is_a_private_two_variant_domain() {
    let declaration = bounded(
        DATE_TIME_SOURCE,
        "pub(super) enum TemporalPlainDifferenceOperation {",
        "\n}\n\n/// Receiver kind selects the default unit and allowed unit range.",
    );
    let variants = declaration
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();

    assert_eq!(variants, ["Until,", "Since,"]);
    assert!(!DATE_TIME_SOURCE.contains("pub enum TemporalPlainDifferenceOperation"));
    assert!(!DATE_TIME_SOURCE.contains("pub(crate) enum TemporalPlainDifferenceOperation"));
    assert!(!declaration.contains("Default"));
}

#[test]
fn all_four_plain_difference_emitters_choose_rounding_and_result_exhaustively() {
    let rounding_negator = bounded(
        DATE_TIME_SOURCE,
        "    pub(super) fn emit_temporal_negate_rounding_mode_if_since(",
        "    pub(super) fn emit_temporal_date_time_difference_settings(",
    );
    assert!(rounding_negator.contains("is_since.load(function);"));
    assert!(rounding_negator.contains("for mode in TemporalRoundingMode::ALL"));
    assert!(rounding_negator.contains("mode.negated().code()"));

    let emitters = [
        (
            DATE_SOURCE,
            "    pub(in crate::builtins) fn emit_temporal_plain_date_until_or_since(",
            "    pub(crate) fn compile_temporal_plain_date_since_until_helper(",
            "\n}",
            "TemporalPlainDateSinceUntilArguments::new(",
            "self.emit_temporal_negate_rounding_mode_if_since(mode_local, parameters.mode, function);",
            "parameters.mode.load(function);",
        ),
        (
            YEAR_MONTH_SOURCE,
            "    pub(in crate::builtins) fn emit_temporal_plain_year_month_until_or_since(",
            "    pub(crate) fn compile_temporal_plain_year_month_since_until_helper(",
            "\n}",
            "TemporalPlainYearMonthSinceUntilArguments::new(",
            "self.emit_temporal_negate_rounding_mode_if_since(mode_local, parameters.mode, function);",
            "parameters.mode.load(function);",
        ),
        (
            TIME_SOURCE,
            "    pub(super) fn emit_temporal_plain_time_until_or_since(",
            "    pub(crate) fn compile_temporal_plain_time_since_until_helper(",
            "    pub(crate) fn emit_temporal_plain_time_fractional_digits_option(",
            "TemporalPlainTimeSinceUntilArguments::new(",
            "self.emit_temporal_negate_rounding_mode_if_since(mode_local, parameters.mode, function);",
            "parameters.mode.load(function);",
        ),
        (
            DATE_TIME_SOURCE,
            "    pub(super) fn emit_temporal_plain_date_time_until_or_since(",
            "    pub(crate) fn compile_temporal_plain_date_time_since_until_helper(",
            "    pub(crate) fn emit_temporal_plain_date_time_to_locale_string(",
            "TemporalPlainDateTimeSinceUntilArguments::new(",
            "TemporalDateTimeDifferenceSettingsPlan::Plain,",
            "is_since.load(function);",
        ),
    ];

    for (source, facade_start, helper_start, helper_end, helper_args, rounding_step, result_step) in
        emitters
    {
        let facade = bounded(source, facade_start, helper_start);
        assert_eq!(
            facade
                .matches("operation: TemporalPlainDifferenceOperation,")
                .count(),
            1,
            "typed operation missing from `{facade_start}`"
        );
        assert_eq!(
            facade.matches("match operation {").count(),
            1,
            "facade must exhaustively encode operation once in `{facade_start}`"
        );
        assert_eq!(
            facade
                .matches("TemporalPlainDifferenceOperation::Until => 0i32,")
                .count(),
            1
        );
        assert_eq!(
            facade
                .matches("TemporalPlainDifferenceOperation::Since => 1i32,")
                .count(),
            1
        );
        assert!(facade.contains(helper_args));
        assert!(facade.contains("GcIndex::Constant(mode as u32)"));
        assert!(facade.contains("self.emit_propagate_current_throw_if_needed(function);"));

        let helper = bounded(source, helper_start, helper_end);
        let arithmetic = if facade_start.contains("plain_date_time_until_or_since") {
            assert_eq!(
                helper.matches("parameters.mode,").count(),
                2,
                "PlainDateTime helper must forward parameters.mode to both settings and arithmetic"
            );
            bounded(
                DIFFERENCE_SOURCE,
                "pub(super) fn emit_temporal_difference_date_time(",
                "    fn emit_temporal_nudge_difference_calendar(",
            )
        } else {
            ""
        };
        let body = format!("{helper}\n{arithmetic}");
        let rounding = body
            .find(rounding_step)
            .unwrap_or_else(|| panic!("missing rounding-mode step in `{helper_start}`"));
        let result = body
            .find(result_step)
            .unwrap_or_else(|| panic!("missing result-negation step in `{helper_start}`"));
        assert!(
            rounding < result,
            "rounding-mode negation must precede result negation in `{helper_start}`"
        );

        let combined = format!("{facade}\n{body}");
        assert!(!combined.contains("since: bool"));
        assert!(!combined.contains("if since"));
        assert!(!combined.contains("negates_result"));
        assert!(!combined.contains("matches!(operation"));
        assert!(!combined.contains("_ =>"));
        assert!(!combined.contains("unreachable!"));
    }
}

#[test]
fn exactly_eight_standard_producers_name_their_plain_difference_operation() {
    assert_eq!(
        STANDARD_SOURCE
            .matches("TemporalPlainDifferenceOperation::Until,")
            .count(),
        4
    );
    assert_eq!(
        STANDARD_SOURCE
            .matches("TemporalPlainDifferenceOperation::Since,")
            .count(),
        4
    );
    for emitter in [
        "emit_temporal_plain_date_until_or_since(",
        "emit_temporal_plain_year_month_until_or_since(",
        "emit_temporal_plain_time_until_or_since(",
        "emit_temporal_plain_date_time_until_or_since(",
    ] {
        assert_eq!(STANDARD_SOURCE.matches(emitter).count(), 2, "`{emitter}`");
        assert!(!STANDARD_SOURCE.contains(&format!("{emitter}false")));
        assert!(!STANDARD_SOURCE.contains(&format!("{emitter}true")));
    }
    assert!(!STANDARD_SOURCE.contains("PlainDateTimeDifference"));
}
