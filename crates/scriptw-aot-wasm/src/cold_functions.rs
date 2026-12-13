//! Optional function placement hints for wtime's native compiler.

use crate::emitted_function::{FunctionIdentity, ModuleFunctionTable};
use crate::{ErrorIntrinsicConstructor, RuntimeHelperId};
use scriptw_ir::{HostBuiltinId, StandardBuiltinId};
use wasm_encoder::{CustomSection, Encode, Section};

pub(crate) const SECTION_NAME: &str = "squid:cold";

fn is_cold_runtime_helper(helper: RuntimeHelperId) -> bool {
    use RuntimeHelperId as H;

    matches!(
        helper,
        // Error paths, guard misses, reflection, proxy dispatch, and direct eval.
        H::SourceDepthOverflow
            | H::JsThrowValue
            | H::JsThrowEqRef
            | H::ClearJsThrowSignal
            | H::RuntimeErrorObject
            | H::RuntimeErrorForThrow
            | H::RuntimeErrorInRealm
            | H::NativeErrorMessageConstruct
            | H::InitNativeErrorIntrinsic
            | H::LexicalBindingUninitialized
            | H::LexicalBindingImmutable
            | H::FrameRetireIdentifierReferences
            | H::GlobalGetterOrMiss
            | H::GlobalReadSiteMiss
            | H::CountedNarrowUnpack
            | H::ForOfAbruptClose
            | H::ModuleRejected
            | H::LegacyReflectionResolve
            | H::LegacyParameterEnvironmentAllocate
            | H::ProxyCall
            | H::ProxyConstruct
            | H::ObjectReadProxy
            | H::NativeDirectEvalFactory
            | H::CachedPropertyReadMiss
            | H::CachedPropertyWriteMiss
            // Temporal calendar and conversion helpers.
            | H::TemporalCalendarIsoDateProbe
            | H::TemporalCalendarIdentifier
            | H::TemporalZonedDateTimeConvert
            | H::TemporalPlainDateConvert
            | H::TemporalChineseYear
            | H::TemporalDangiYear
            | H::TemporalUmmAlQuraYear
            | H::TemporalUmmAlQuraEpoch
            | H::TemporalCalendarProjectDate
            | H::TemporalCalendarFieldsToIso
            | H::TemporalCalendarDaysInMonth
            | H::TemporalCalendarBalanceYearMonth
            | H::TemporalCalendarDifferenceDate
            | H::TemporalCalendarCanonicalize
            | H::TemporalCalendarAddDate
            | H::TemporalDateFieldValue
            | H::TemporalResolveZoneIdentifier
            | H::TemporalParseTimeZoneValue
            | H::TemporalZoneSnapshot
            | H::TemporalZoneSnapshotIsoRecord
            | H::TemporalCheckedPossibleEpochs
            | H::TemporalGetEpochNanosecondsFor
            | H::TemporalParsedZonedEpoch
            | H::TemporalZonedCalendarWindowEndpoint
            | H::TemporalZonedDateDifference
            | H::TemporalAddZonedInternalDuration
            | H::TemporalZonedNudgeToCalendarUnit
            | H::TemporalRoundZonedRelativeDuration
            | H::TemporalRelativeNudgeToCalendarUnit
            | H::TemporalDurationRelativeToOption
            | H::TemporalDurationRoundPlainRelative
            | H::TemporalZonedDateTimeIsoField
            | H::TemporalPlainDateIsoField
            | H::TemporalPlainDateTimeIsoField
            | H::TemporalPlainYearMonthIsoField
            | H::TemporalNowPlainIso
            | H::TemporalPlainDateTimeConvert
            | H::TemporalPlainYearMonthConvert
            | H::TemporalPlainMonthDayConvert
            | H::TemporalPlainTimeConvert
            | H::TemporalDurationConvert
            | H::TemporalZonedDateTimeSinceUntil
            | H::TemporalPlainDateTimeSinceUntil
            | H::TemporalPlainYearMonthSinceUntil
            | H::TemporalPlainDateSinceUntil
            | H::TemporalPlainTimeSinceUntil
            | H::TemporalInstantSinceUntil
            | H::TemporalZonedDateTimeAddSubtract
            | H::TemporalPlainYearMonthAddSubtract
            | H::TemporalPlainDateTimeAddSubtract
            | H::TemporalPlainDateAddSubtract
            | H::TemporalDurationAddSubtract
            | H::TemporalInstantAddSubtract
            | H::TemporalPlainTimeAddSubtract
            | H::TemporalInstantToString
            | H::TemporalZonedDateTimeToString
            | H::TemporalPlainDateTimeToString
            | H::TemporalPlainTimeToString
            | H::TemporalDurationToString
            | H::TemporalPlainDateToString
            | H::TemporalPlainYearMonthToString
            | H::TemporalPlainMonthDayToString
            | H::IntlCreateDateTimeFormat
            // Lazy realm materializers.
            | H::RealmEnsureTemporal
            | H::RealmEnsureBinaryData
            | H::RealmEnsureErrors
            | H::RealmEnsureConstructor
            | H::RealmEnsureDate
            | H::RealmEnsureRegExp
            | H::RealmEnsureIntl
            // BigInt operations.
            | H::BigIntEquality
            | H::BigIntArithmetic
            // `with` statement environment lookups.
            | H::WithEnvironmentHasBinding
            | H::WithEnvironmentGetBindingValueSloppy
            | H::WithEnvironmentGetBindingValueStrict
            // Rare Object meta-operations.
            | H::ObjectSetPrototypeOf
            | H::ObjectPreventExtensions
            | H::ObjectIsExtensible
            | H::ObjectOwnKeys
            | H::ObjectGetOwnProperty
            | H::ObjectDelete
            | H::ObjectToPropertyDescriptor
            | H::ObjectDefineOwnProperty
            | H::ObjectDefineProperties
            // Date, RegExp named-group decoding, and Array.fromAsync helpers.
            | H::DateComponentsFromTime
            | H::DateMakeDateFromComponents
            | H::DateLocalOffset
            | H::DateUtcTimeClipFromMakeDate
            | H::DateParseString
            | H::DateLocalString
            | H::RegExpNamedGroups
            | H::ArrayFromAsyncCloseOrReject
            | H::ArrayFromAsyncDrive
            | H::ArrayFromAsyncAwait
            // Private class elements and fields.
            | H::PrivateElementAdd
            | H::PrivateFieldDefine
            // AsyncGenerator runtime helpers.
            | H::AsyncGeneratorStartBody
            | H::AsyncGeneratorDrainQueue
            | H::AsyncGeneratorAwaitReactions
            | H::AsyncGeneratorYieldReactions
            | H::AsyncGeneratorYieldReturnReactions
            | H::AsyncGeneratorAwaitReturnReactions
            | H::AsyncFromSyncIteratorMethod
            | H::AsyncGeneratorYieldStarStep
            // Slow decimal-to-binary64 fallback.
            | H::DecimalToBinary64
            // Program checkpoint, timer, waiter, snapshot, cancellation, and config helpers.
            | H::ProgramCheckpointDiagnostics
            | H::ProgramTimerDrain
            | H::ProgramWaiterDrain
            | H::ProgramWaiterPoll
            | H::EmbeddingCheckpoint
            | H::ProgramCheckpointRun
            | H::SnapshotGlobalBuiltinRow
            | H::EmbeddingCancel
            | H::EmbeddingSetMaxSourceCallDepth
            // Global declaration verification and installation.
            | H::GlobalLexicalDeclarationCheck
            | H::GlobalVarDeclarationCheck
            | H::GlobalVarDeclarationInstall
            // Dynamic source and ShadowRealm program hooks.
            | H::PreparedDynamicFunction
            | H::PreparedScript
            | H::RealmModuleImport
    )
}

fn is_cold_temporal_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    matches!(
        builtin,
        B::TemporalPlainDateConstructor
            | B::TemporalPlainDateFrom
            | B::TemporalPlainDateCompare
            | B::TemporalPlainDatePrototypeCalendarIdGetter
            | B::TemporalPlainDatePrototypeEraGetter
            | B::TemporalPlainDatePrototypeEraYearGetter
            | B::TemporalPlainDatePrototypeYearGetter
            | B::TemporalPlainDatePrototypeMonthGetter
            | B::TemporalPlainDatePrototypeMonthCodeGetter
            | B::TemporalPlainDatePrototypeDayGetter
            | B::TemporalPlainDatePrototypeDayOfWeekGetter
            | B::TemporalPlainDatePrototypeDayOfYearGetter
            | B::TemporalPlainDatePrototypeWeekOfYearGetter
            | B::TemporalPlainDatePrototypeYearOfWeekGetter
            | B::TemporalPlainDatePrototypeDaysInWeekGetter
            | B::TemporalPlainDatePrototypeDaysInMonthGetter
            | B::TemporalPlainDatePrototypeDaysInYearGetter
            | B::TemporalPlainDatePrototypeMonthsInYearGetter
            | B::TemporalPlainDatePrototypeInLeapYearGetter
            | B::TemporalPlainDatePrototypeWith
            | B::TemporalPlainDatePrototypeWithCalendar
            | B::TemporalPlainDatePrototypeEquals
            | B::TemporalPlainDatePrototypeToString
            | B::TemporalPlainDatePrototypeToJson
            | B::TemporalPlainDatePrototypeToLocaleString
            | B::TemporalPlainDatePrototypeValueOf
            | B::TemporalPlainDatePrototypeAdd
            | B::TemporalPlainDatePrototypeSubtract
            | B::TemporalPlainDatePrototypeUntil
            | B::TemporalPlainDatePrototypeSince
            | B::TemporalPlainDatePrototypeToPlainDateTime
            | B::TemporalPlainDatePrototypeToPlainYearMonth
            | B::TemporalPlainDatePrototypeToPlainMonthDay
            | B::TemporalPlainTimeConstructor
            | B::TemporalPlainTimeFrom
            | B::TemporalPlainTimeCompare
            | B::TemporalPlainTimePrototypeHourGetter
            | B::TemporalPlainTimePrototypeMinuteGetter
            | B::TemporalPlainTimePrototypeSecondGetter
            | B::TemporalPlainTimePrototypeMillisecondGetter
            | B::TemporalPlainTimePrototypeMicrosecondGetter
            | B::TemporalPlainTimePrototypeNanosecondGetter
            | B::TemporalPlainTimePrototypeWith
            | B::TemporalPlainTimePrototypeAdd
            | B::TemporalPlainTimePrototypeSubtract
            | B::TemporalPlainTimePrototypeUntil
            | B::TemporalPlainTimePrototypeSince
            | B::TemporalPlainTimePrototypeRound
            | B::TemporalPlainTimePrototypeEquals
            | B::TemporalPlainTimePrototypeToString
            | B::TemporalPlainTimePrototypeToJson
            | B::TemporalPlainTimePrototypeToLocaleString
            | B::TemporalPlainTimePrototypeValueOf
            | B::TemporalPlainYearMonthConstructor
            | B::TemporalPlainYearMonthFrom
            | B::TemporalPlainYearMonthCompare
            | B::TemporalPlainYearMonthPrototypeCalendarIdGetter
            | B::TemporalPlainYearMonthPrototypeEraGetter
            | B::TemporalPlainYearMonthPrototypeEraYearGetter
            | B::TemporalPlainYearMonthPrototypeYearGetter
            | B::TemporalPlainYearMonthPrototypeMonthGetter
            | B::TemporalPlainYearMonthPrototypeMonthCodeGetter
            | B::TemporalPlainYearMonthPrototypeDaysInYearGetter
            | B::TemporalPlainYearMonthPrototypeDaysInMonthGetter
            | B::TemporalPlainYearMonthPrototypeMonthsInYearGetter
            | B::TemporalPlainYearMonthPrototypeInLeapYearGetter
            | B::TemporalPlainYearMonthPrototypeWith
            | B::TemporalPlainYearMonthPrototypeAdd
            | B::TemporalPlainYearMonthPrototypeSubtract
            | B::TemporalPlainYearMonthPrototypeUntil
            | B::TemporalPlainYearMonthPrototypeSince
            | B::TemporalPlainYearMonthPrototypeEquals
            | B::TemporalPlainYearMonthPrototypeToString
            | B::TemporalPlainYearMonthPrototypeToJson
            | B::TemporalPlainYearMonthPrototypeToLocaleString
            | B::TemporalPlainYearMonthPrototypeValueOf
            | B::TemporalPlainYearMonthPrototypeToPlainDate
            | B::TemporalPlainMonthDayConstructor
            | B::TemporalPlainMonthDayFrom
            | B::TemporalPlainMonthDayPrototypeCalendarIdGetter
            | B::TemporalPlainMonthDayPrototypeMonthCodeGetter
            | B::TemporalPlainMonthDayPrototypeDayGetter
            | B::TemporalPlainMonthDayPrototypeWith
            | B::TemporalPlainMonthDayPrototypeEquals
            | B::TemporalPlainMonthDayPrototypeToString
            | B::TemporalPlainMonthDayPrototypeToJson
            | B::TemporalPlainMonthDayPrototypeToLocaleString
            | B::TemporalPlainMonthDayPrototypeValueOf
            | B::TemporalPlainMonthDayPrototypeToPlainDate
            | B::TemporalPlainDateTimeConstructor
            | B::TemporalPlainDateTimeFrom
            | B::TemporalPlainDateTimeCompare
            | B::TemporalPlainDateTimePrototypeCalendarIdGetter
            | B::TemporalPlainDateTimePrototypeEraGetter
            | B::TemporalPlainDateTimePrototypeEraYearGetter
            | B::TemporalPlainDateTimePrototypeYearGetter
            | B::TemporalPlainDateTimePrototypeMonthGetter
            | B::TemporalPlainDateTimePrototypeMonthCodeGetter
            | B::TemporalPlainDateTimePrototypeDayGetter
            | B::TemporalPlainDateTimePrototypeHourGetter
            | B::TemporalPlainDateTimePrototypeMinuteGetter
            | B::TemporalPlainDateTimePrototypeSecondGetter
            | B::TemporalPlainDateTimePrototypeMillisecondGetter
            | B::TemporalPlainDateTimePrototypeMicrosecondGetter
            | B::TemporalPlainDateTimePrototypeNanosecondGetter
            | B::TemporalPlainDateTimePrototypeDayOfWeekGetter
            | B::TemporalPlainDateTimePrototypeDayOfYearGetter
            | B::TemporalPlainDateTimePrototypeWeekOfYearGetter
            | B::TemporalPlainDateTimePrototypeYearOfWeekGetter
            | B::TemporalPlainDateTimePrototypeDaysInWeekGetter
            | B::TemporalPlainDateTimePrototypeDaysInMonthGetter
            | B::TemporalPlainDateTimePrototypeDaysInYearGetter
            | B::TemporalPlainDateTimePrototypeMonthsInYearGetter
            | B::TemporalPlainDateTimePrototypeInLeapYearGetter
            | B::TemporalPlainDateTimePrototypeWith
            | B::TemporalPlainDateTimePrototypeWithPlainTime
            | B::TemporalPlainDateTimePrototypeWithCalendar
            | B::TemporalPlainDateTimePrototypeAdd
            | B::TemporalPlainDateTimePrototypeSubtract
            | B::TemporalPlainDateTimePrototypeUntil
            | B::TemporalPlainDateTimePrototypeSince
            | B::TemporalPlainDateTimePrototypeRound
            | B::TemporalPlainDateTimePrototypeEquals
            | B::TemporalPlainDateTimePrototypeToString
            | B::TemporalPlainDateTimePrototypeToJson
            | B::TemporalPlainDateTimePrototypeToLocaleString
            | B::TemporalPlainDateTimePrototypeValueOf
            | B::TemporalPlainDateTimePrototypeToPlainDate
            | B::TemporalPlainDateTimePrototypeToPlainTime
            | B::TemporalPlainDateTimePrototypeToZonedDateTime
            | B::TemporalDurationConstructor
            | B::TemporalDurationFrom
            | B::TemporalDurationCompare
            | B::TemporalDurationPrototypeYearsGetter
            | B::TemporalDurationPrototypeMonthsGetter
            | B::TemporalDurationPrototypeWeeksGetter
            | B::TemporalDurationPrototypeDaysGetter
            | B::TemporalDurationPrototypeHoursGetter
            | B::TemporalDurationPrototypeMinutesGetter
            | B::TemporalDurationPrototypeSecondsGetter
            | B::TemporalDurationPrototypeMillisecondsGetter
            | B::TemporalDurationPrototypeMicrosecondsGetter
            | B::TemporalDurationPrototypeNanosecondsGetter
            | B::TemporalDurationPrototypeSignGetter
            | B::TemporalDurationPrototypeBlankGetter
            | B::TemporalDurationPrototypeWith
            | B::TemporalDurationPrototypeNegated
            | B::TemporalDurationPrototypeAbs
            | B::TemporalDurationPrototypeAdd
            | B::TemporalDurationPrototypeSubtract
            | B::TemporalDurationPrototypeRound
            | B::TemporalDurationPrototypeTotal
            | B::TemporalDurationPrototypeToString
            | B::TemporalDurationPrototypeToJson
            | B::TemporalDurationPrototypeToLocaleString
            | B::TemporalDurationPrototypeValueOf
            | B::TemporalNowInstant
            | B::TemporalNowTimeZoneId
            | B::TemporalNowZonedDateTimeIso
            | B::TemporalNowPlainDateTimeIso
            | B::TemporalNowPlainDateIso
            | B::TemporalNowPlainTimeIso
            | B::TemporalInstantConstructor
            | B::TemporalInstantFrom
            | B::TemporalInstantCompare
            | B::TemporalInstantFromEpochMilliseconds
            | B::TemporalInstantFromEpochNanoseconds
            | B::TemporalInstantPrototypeEpochMillisecondsGetter
            | B::TemporalInstantPrototypeEpochNanosecondsGetter
            | B::TemporalInstantPrototypeAdd
            | B::TemporalInstantPrototypeSubtract
            | B::TemporalInstantPrototypeRound
            | B::TemporalInstantPrototypeUntil
            | B::TemporalInstantPrototypeSince
            | B::TemporalInstantPrototypeEquals
            | B::TemporalInstantPrototypeToString
            | B::TemporalInstantPrototypeToLocaleString
            | B::TemporalInstantPrototypeToJson
            | B::TemporalInstantPrototypeValueOf
            | B::TemporalInstantPrototypeToZonedDateTimeIso
            | B::TemporalZonedDateTimeConstructor
            | B::TemporalZonedDateTimeFrom
            | B::TemporalZonedDateTimePrototypeEpochMillisecondsGetter
            | B::TemporalZonedDateTimePrototypeEpochNanosecondsGetter
            | B::TemporalZonedDateTimePrototypeOffsetGetter
            | B::TemporalZonedDateTimePrototypeOffsetNanosecondsGetter
            | B::TemporalZonedDateTimePrototypeTimeZoneIdGetter
            | B::TemporalZonedDateTimePrototypeCalendarIdGetter
            | B::TemporalZonedDateTimePrototypeEraGetter
            | B::TemporalZonedDateTimePrototypeEraYearGetter
            | B::TemporalZonedDateTimePrototypeYearGetter
            | B::TemporalZonedDateTimePrototypeMonthGetter
            | B::TemporalZonedDateTimePrototypeMonthCodeGetter
            | B::TemporalZonedDateTimePrototypeDayGetter
            | B::TemporalZonedDateTimePrototypeHourGetter
            | B::TemporalZonedDateTimePrototypeMinuteGetter
            | B::TemporalZonedDateTimePrototypeSecondGetter
            | B::TemporalZonedDateTimePrototypeMillisecondGetter
            | B::TemporalZonedDateTimePrototypeMicrosecondGetter
            | B::TemporalZonedDateTimePrototypeNanosecondGetter
            | B::TemporalZonedDateTimePrototypeEquals
            | B::TemporalZonedDateTimePrototypeToInstant
            | B::TemporalZonedDateTimePrototypeToPlainDateTime
            | B::TemporalZonedDateTimePrototypeWithTimeZone
            | B::TemporalZonedDateTimePrototypeWithCalendar
            | B::TemporalZonedDateTimePrototypeAdd
            | B::TemporalZonedDateTimePrototypeSubtract
            | B::TemporalZonedDateTimePrototypeUntil
            | B::TemporalZonedDateTimePrototypeSince
            | B::TemporalZonedDateTimeCompare
            | B::TemporalZonedDateTimePrototypeDayOfWeekGetter
            | B::TemporalZonedDateTimePrototypeDayOfYearGetter
            | B::TemporalZonedDateTimePrototypeWeekOfYearGetter
            | B::TemporalZonedDateTimePrototypeYearOfWeekGetter
            | B::TemporalZonedDateTimePrototypeDaysInWeekGetter
            | B::TemporalZonedDateTimePrototypeDaysInMonthGetter
            | B::TemporalZonedDateTimePrototypeDaysInYearGetter
            | B::TemporalZonedDateTimePrototypeMonthsInYearGetter
            | B::TemporalZonedDateTimePrototypeInLeapYearGetter
            | B::TemporalZonedDateTimePrototypeToString
            | B::TemporalZonedDateTimePrototypeToJson
            | B::TemporalZonedDateTimePrototypeValueOf
            | B::TemporalZonedDateTimePrototypeToLocaleString
            | B::TemporalZonedDateTimePrototypeToPlainTime
            | B::TemporalZonedDateTimePrototypeWithPlainTime
            | B::TemporalZonedDateTimePrototypeRound
            | B::TemporalZonedDateTimePrototypeGetTimeZoneTransition
            | B::TemporalZonedDateTimePrototypeHoursInDayGetter
            | B::TemporalZonedDateTimePrototypeStartOfDay
            | B::TemporalPlainDatePrototypeToZonedDateTime
            | B::TemporalZonedDateTimePrototypeWith
            | B::TemporalZonedDateTimePrototypeToPlainDate
    )
}

fn is_cold_intl_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    matches!(
        builtin,
        B::IntlGetCanonicalLocales
            | B::IntlLocaleConstructor
            | B::IntlLocalePrototypeLanguageGetter
            | B::IntlLocalePrototypeScriptGetter
            | B::IntlLocalePrototypeRegionGetter
            | B::IntlLocalePrototypeBaseNameGetter
            | B::IntlLocalePrototypeCalendarGetter
            | B::IntlLocalePrototypeCollationGetter
            | B::IntlLocalePrototypeFirstDayOfWeekGetter
            | B::IntlLocalePrototypeHourCycleGetter
            | B::IntlLocalePrototypeCaseFirstGetter
            | B::IntlLocalePrototypeNumericGetter
            | B::IntlLocalePrototypeNumberingSystemGetter
            | B::IntlLocalePrototypeVariantsGetter
            | B::IntlLocalePrototypeMaximize
            | B::IntlLocalePrototypeMinimize
            | B::IntlLocalePrototypeGetCalendars
            | B::IntlLocalePrototypeGetCollations
            | B::IntlLocalePrototypeGetTimeZones
            | B::IntlLocalePrototypeGetNumberingSystems
            | B::IntlLocalePrototypeGetHourCycles
            | B::IntlLocalePrototypeGetTextInfo
            | B::IntlLocalePrototypeGetWeekInfo
            | B::IntlLocalePrototypeToString
            | B::IntlDateTimeFormatConstructor
            | B::IntlDateTimeFormatSupportedLocalesOf
            | B::IntlDateTimeFormatPrototypeResolvedOptions
            | B::IntlDateTimeFormatPrototypeFormatGetter
            | B::IntlDateTimeFormatPrototypeFormatToParts
            | B::IntlDateTimeFormatPrototypeFormatRange
            | B::IntlDateTimeFormatPrototypeFormatRangeToParts
            | B::IntlDateTimeFormatBoundFormat
            | B::IntlNumberFormatConstructor
            | B::IntlNumberFormatSupportedLocalesOf
            | B::IntlNumberFormatPrototypeResolvedOptions
            | B::IntlNumberFormatPrototypeFormatGetter
            | B::IntlNumberFormatPrototypeFormatToParts
            | B::IntlNumberFormatPrototypeFormatRange
            | B::IntlNumberFormatPrototypeFormatRangeToParts
            | B::IntlNumberFormatBoundFormat
            | B::IntlPluralRulesConstructor
            | B::IntlPluralRulesSupportedLocalesOf
            | B::IntlPluralRulesPrototypeResolvedOptions
            | B::IntlPluralRulesPrototypeSelect
            | B::IntlPluralRulesPrototypeSelectRange
            | B::IntlListFormatConstructor
            | B::IntlListFormatSupportedLocalesOf
            | B::IntlListFormatPrototypeResolvedOptions
            | B::IntlListFormatPrototypeFormat
            | B::IntlListFormatPrototypeFormatToParts
            | B::IntlCollatorConstructor
            | B::IntlCollatorSupportedLocalesOf
            | B::IntlCollatorPrototypeResolvedOptions
            | B::IntlCollatorPrototypeCompareGetter
            | B::IntlCollatorBoundCompare
            | B::IntlDisplayNamesConstructor
            | B::IntlDisplayNamesSupportedLocalesOf
            | B::IntlDisplayNamesPrototypeResolvedOptions
            | B::IntlDisplayNamesPrototypeOf
            | B::IntlRelativeTimeFormatConstructor
            | B::IntlRelativeTimeFormatSupportedLocalesOf
            | B::IntlRelativeTimeFormatPrototypeResolvedOptions
            | B::IntlRelativeTimeFormatPrototypeFormat
            | B::IntlRelativeTimeFormatPrototypeFormatToParts
            | B::IntlSegmenterConstructor
            | B::IntlSegmenterSupportedLocalesOf
            | B::IntlSegmenterPrototypeSegment
            | B::IntlSegmenterPrototypeResolvedOptions
            | B::IntlSegmentsPrototypeContaining
            | B::IntlSegmentsPrototypeIterator
            | B::IntlSegmentIteratorPrototypeNext
            | B::IntlDurationFormatConstructor
            | B::IntlDurationFormatSupportedLocalesOf
            | B::IntlDurationFormatPrototypeResolvedOptions
            | B::IntlDurationFormatPrototypeFormat
            | B::IntlDurationFormatPrototypeFormatToParts
            | B::IntlSupportedValuesOf
    )
}

fn is_cold_date_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    matches!(
        builtin,
        B::DateConstructor
            | B::DateNow
            | B::DateParse
            | B::DateUtc
            | B::DatePrototypeGetTime
            | B::DatePrototypeSetTime
            | B::DatePrototypeValueOf
            | B::DatePrototypeGetFullYear
            | B::DatePrototypeGetUtcFullYear
            | B::DatePrototypeGetMonth
            | B::DatePrototypeGetUtcMonth
            | B::DatePrototypeGetDate
            | B::DatePrototypeGetUtcDate
            | B::DatePrototypeGetDay
            | B::DatePrototypeGetUtcDay
            | B::DatePrototypeGetHours
            | B::DatePrototypeGetUtcHours
            | B::DatePrototypeGetMinutes
            | B::DatePrototypeGetUtcMinutes
            | B::DatePrototypeGetSeconds
            | B::DatePrototypeGetUtcSeconds
            | B::DatePrototypeGetMilliseconds
            | B::DatePrototypeGetUtcMilliseconds
            | B::DatePrototypeGetTimezoneOffset
            | B::DatePrototypeGetYear
            | B::DatePrototypeSetYear
            | B::DatePrototypeSetFullYear
            | B::DatePrototypeSetUtcFullYear
            | B::DatePrototypeSetMonth
            | B::DatePrototypeSetUtcMonth
            | B::DatePrototypeSetDate
            | B::DatePrototypeSetUtcDate
            | B::DatePrototypeSetHours
            | B::DatePrototypeSetUtcHours
            | B::DatePrototypeSetMinutes
            | B::DatePrototypeSetUtcMinutes
            | B::DatePrototypeSetSeconds
            | B::DatePrototypeSetUtcSeconds
            | B::DatePrototypeSetMilliseconds
            | B::DatePrototypeSetUtcMilliseconds
            | B::DatePrototypeToIsoString
            | B::DatePrototypeToJson
            | B::DatePrototypeToPrimitive
            | B::DatePrototypeToDateString
            | B::DatePrototypeToLocaleDateString
            | B::DatePrototypeToLocaleString
            | B::DatePrototypeToLocaleTimeString
            | B::DatePrototypeToTemporalInstant
            | B::DatePrototypeToTimeString
            | B::DatePrototypeToString
            | B::DatePrototypeToUtcString
    )
}

fn is_cold_binary_data_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    matches!(
        builtin,
        // Cold DataView builtins (keep constructor, getUint32, and getFloat64 hot).
        B::DataViewPrototypeBufferGetter
            | B::DataViewPrototypeByteLengthGetter
            | B::DataViewPrototypeByteOffsetGetter
            | B::DataViewPrototypeGetUint8
            | B::DataViewPrototypeSetUint8
            | B::DataViewPrototypeGetInt8
            | B::DataViewPrototypeSetInt8
            | B::DataViewPrototypeGetUint16
            | B::DataViewPrototypeSetUint16
            | B::DataViewPrototypeGetInt16
            | B::DataViewPrototypeSetInt16
            | B::DataViewPrototypeSetUint32
            | B::DataViewPrototypeGetInt32
            | B::DataViewPrototypeSetInt32
            | B::DataViewPrototypeGetFloat16
            | B::DataViewPrototypeSetFloat16
            | B::DataViewPrototypeGetFloat32
            | B::DataViewPrototypeSetFloat32
            | B::DataViewPrototypeSetFloat64
            | B::DataViewPrototypeGetBigInt64
            | B::DataViewPrototypeSetBigInt64
            | B::DataViewPrototypeGetBigUint64
            | B::DataViewPrototypeSetBigUint64
            // ArrayBuffer and SharedArrayBuffer builtins (keep ArrayBufferIsView hot).
            | B::ArrayBufferConstructor
            | B::SharedArrayBufferConstructor
            | B::ArrayBufferSpeciesGetter
            | B::ArrayBufferPrototypeByteLengthGetter
            | B::SharedArrayBufferPrototypeByteLengthGetter
            | B::SharedArrayBufferPrototypeMaxByteLengthGetter
            | B::SharedArrayBufferPrototypeGrowableGetter
            | B::SharedArrayBufferPrototypeGrow
            | B::ArrayBufferPrototypeDetachedGetter
            | B::ArrayBufferPrototypeMaxByteLengthGetter
            | B::ArrayBufferPrototypeResizableGetter
            | B::ArrayBufferPrototypeResize
            | B::ArrayBufferPrototypeSlice
            | B::SharedArrayBufferPrototypeSlice
            | B::ArrayBufferPrototypeTransfer
            | B::ArrayBufferPrototypeTransferToFixedLength
            | B::ArrayBufferPrototypeTransferToImmutable
            | B::ArrayBufferPrototypeSliceToImmutable
            | B::ArrayBufferPrototypeImmutableGetter
            // Non-Uint8Array TypedArray constructors, abstract base, and species.
            | B::TypedArrayConstructor
            | B::TypedArraySpeciesGetter
            | B::Int8ArrayConstructor
            | B::Uint8ClampedArrayConstructor
            | B::Int16ArrayConstructor
            | B::Uint16ArrayConstructor
            | B::Int32ArrayConstructor
            | B::Uint32ArrayConstructor
            | B::Float16ArrayConstructor
            | B::Float32ArrayConstructor
            | B::Float64ArrayConstructor
            | B::BigInt64ArrayConstructor
            | B::BigUint64ArrayConstructor
            // Uint8Array base64/hex codec methods.
            | B::Uint8ArrayFromBase64
            | B::Uint8ArrayFromHex
            | B::Uint8ArrayPrototypeSetFromBase64
            | B::Uint8ArrayPrototypeSetFromHex
            | B::Uint8ArrayPrototypeToBase64
            | B::Uint8ArrayPrototypeToHex
            // Rare/exotic TypedArray.prototype methods (keep core Uint8Array ops hot).
            | B::TypedArrayPrototypeToLocaleString
            | B::TypedArrayPrototypeToString
            | B::TypedArrayPrototypeJoin
            | B::TypedArrayPrototypeKeys
            | B::TypedArrayPrototypeEntries
            | B::TypedArrayPrototypeLastIndexOf
            | B::TypedArrayPrototypeFind
            | B::TypedArrayPrototypeFindIndex
            | B::TypedArrayPrototypeFindLast
            | B::TypedArrayPrototypeFindLastIndex
            | B::TypedArrayPrototypeEvery
            | B::TypedArrayPrototypeSome
            | B::TypedArrayPrototypeMap
            | B::TypedArrayPrototypeFilter
            | B::TypedArrayPrototypeForEach
            | B::TypedArrayPrototypeReduce
            | B::TypedArrayPrototypeReduceRight
            | B::TypedArrayPrototypeReverse
            | B::TypedArrayPrototypeSort
            | B::TypedArrayPrototypeToReversed
            | B::TypedArrayPrototypeToSorted
            | B::TypedArrayPrototypeWith
    )
}

fn is_cold_iterator_and_generator_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    // Keep core built-in iterator `.next` and identity methods hot:
    // ArrayIteratorNext, ArrayIteratorIdentity, StringIteratorNext,
    // StringPrototypeIterator, MapIteratorNext, SetIteratorNext,
    // RegExpStringIteratorNext, AsyncIteratorIdentity.
    matches!(
        builtin,
        B::AsyncIteratorPrototypeAsyncDispose
            | B::AsyncIteratorPrototypeAsyncDisposeFulfilled
            | B::IteratorConstructor
            | B::IteratorFrom
            | B::IteratorConcat
            | B::IteratorConcatNext
            | B::IteratorConcatReturn
            | B::IteratorZip
            | B::IteratorZipKeyed
            | B::IteratorZipNext
            | B::IteratorZipReturn
            | B::IteratorHelperNext
            | B::IteratorHelperReturn
            | B::IteratorPrototypeToArray
            | B::IteratorPrototypeForEach
            | B::IteratorPrototypeEvery
            | B::IteratorPrototypeSome
            | B::IteratorPrototypeFind
            | B::IteratorPrototypeReduce
            | B::IteratorPrototypeMap
            | B::IteratorMapNext
            | B::IteratorMapReturn
            | B::IteratorPrototypeFilter
            | B::IteratorFilterNext
            | B::IteratorFilterReturn
            | B::IteratorPrototypeFlatMap
            | B::IteratorFlatMapNext
            | B::IteratorFlatMapReturn
            | B::IteratorPrototypeTake
            | B::IteratorTakeNext
            | B::IteratorTakeReturn
            | B::IteratorPrototypeDrop
            | B::IteratorDropNext
            | B::IteratorDropReturn
            | B::IteratorPrototypeConstructorGetter
            | B::IteratorPrototypeConstructorSetter
            | B::IteratorPrototypeSymbolDispose
            | B::IteratorPrototypeToStringTagGetter
            | B::IteratorPrototypeToStringTagSetter
            | B::IteratorFromWrapperNext
            | B::IteratorFromWrapperReturn
            | B::IteratorPrototypeChunks
            | B::IteratorPrototypeWindows
            | B::IteratorBufferedNext
            | B::IteratorBufferedReturn
            | B::IteratorPrototypeIncludes
            | B::IteratorPrototypeJoin
            // Generators and AsyncGenerators.
            | B::GeneratorPrototypeNext
            | B::GeneratorPrototypeReturn
            | B::GeneratorPrototypeThrow
            | B::AsyncGeneratorPrototypeNext
            | B::AsyncGeneratorPrototypeReturn
            | B::AsyncGeneratorPrototypeThrow
    )
}

fn is_cold_standard_builtin(builtin: StandardBuiltinId) -> bool {
    use StandardBuiltinId as B;

    ErrorIntrinsicConstructor::from_builtin(builtin).is_some()
        || is_cold_temporal_builtin(builtin)
        || is_cold_intl_builtin(builtin)
        || is_cold_date_builtin(builtin)
        || is_cold_binary_data_builtin(builtin)
        || is_cold_iterator_and_generator_builtin(builtin)
        || matches!(
            builtin,
            // Non-constructor Error and DOMException builtins.
            B::ErrorIsError
                | B::ErrorPrototypeToString
                | B::ErrorPrototypeStackGetter
                | B::ErrorPrototypeStackSetter
                | B::ThrowTypeError
                | B::DOMExceptionPrototypeNameGetter
                | B::DOMExceptionPrototypeMessageGetter
                | B::DOMExceptionPrototypeCodeGetter
                // Atomics.
                | B::AtomicsAdd
                | B::AtomicsAnd
                | B::AtomicsCompareExchange
                | B::AtomicsExchange
                | B::AtomicsLoad
                | B::AtomicsNotify
                | B::AtomicsOr
                | B::AtomicsPause
                | B::AtomicsStore
                | B::AtomicsSub
                | B::AtomicsWait
                | B::AtomicsWaitAsync
                | B::AtomicsXor
                | B::AtomicsIsLockFree
                // Reflect.
                | B::ReflectConstruct
                | B::ReflectApply
                | B::ReflectGet
                | B::ReflectGetPrototypeOf
                | B::ReflectGetOwnPropertyDescriptor
                | B::ReflectSet
                | B::ReflectHas
                | B::ReflectDefineProperty
                | B::ReflectDeleteProperty
                | B::ReflectIsExtensible
                | B::ReflectPreventExtensions
                | B::ReflectSetPrototypeOf
                | B::ReflectOwnKeys
                // DisposableStack and AsyncDisposableStack.
                | B::DisposableStackConstructor
                | B::DisposableStackPrototypeUse
                | B::DisposableStackPrototypeAdopt
                | B::DisposableStackPrototypeDefer
                | B::DisposableStackPrototypeMove
                | B::DisposableStackPrototypeDispose
                | B::DisposableStackPrototypeDisposedGetter
                | B::AsyncDisposableStackConstructor
                | B::AsyncDisposableStackPrototypeUse
                | B::AsyncDisposableStackPrototypeAdopt
                | B::AsyncDisposableStackPrototypeDefer
                | B::AsyncDisposableStackPrototypeMove
                | B::AsyncDisposableStackPrototypeDisposeAsync
                | B::AsyncDisposableStackPrototypeDisposedGetter
                | B::AsyncDisposableStackDisposeAsyncFulfilled
                | B::AsyncDisposableStackDisposeAsyncRejected
                // WeakRef, FinalizationRegistry, and WeakSet (keep WeakMap hot).
                | B::WeakRefConstructor
                | B::WeakRefPrototypeDeref
                | B::FinalizationRegistryConstructor
                | B::FinalizationRegistryPrototypeRegister
                | B::FinalizationRegistryPrototypeUnregister
                | B::WeakSetConstructor
                | B::WeakSetPrototypeAdd
                | B::WeakSetPrototypeDelete
                | B::WeakSetPrototypeHas
                // BigInt.
                | B::BigIntConstructor
                | B::BigIntAsIntN
                | B::BigIntAsUintN
                | B::BigIntPrototypeToString
                | B::BigIntPrototypeToLocaleString
                | B::BigIntPrototypeValueOf
                // ShadowRealm and AbstractModuleSource.
                | B::ShadowRealmConstructor
                | B::ShadowRealmPrototypeEvaluate
                | B::ShadowRealmPrototypeImportValue
                | B::ShadowRealmWrappedFunctionCall
                | B::ShadowRealmImportFulfilled
                | B::ShadowRealmImportRejected
                | B::AbstractModuleSourceConstructor
                | B::AbstractModuleSourcePrototypeToStringTagGetter
                // Annex B HTML String.prototype methods, escape/unescape, locale/rare
                // formatting, and legacy Object/RegExp accessors.
                | B::StringPrototypeAnchor
                | B::StringPrototypeBig
                | B::StringPrototypeBlink
                | B::StringPrototypeBold
                | B::StringPrototypeFixed
                | B::StringPrototypeFontcolor
                | B::StringPrototypeFontsize
                | B::StringPrototypeItalics
                | B::StringPrototypeLink
                | B::StringPrototypeSmall
                | B::StringPrototypeStrike
                | B::StringPrototypeSub
                | B::StringPrototypeSubstr
                | B::StringPrototypeSup
                | B::Escape
                | B::Unescape
                | B::StringPrototypeNormalize
                | B::StringPrototypeLocaleCompare
                | B::StringPrototypeToLocaleLowerCase
                | B::StringPrototypeToLocaleUpperCase
                | B::NumberPrototypeToLocaleString
                | B::NumberPrototypeToExponential
                | B::NumberPrototypeToPrecision
                | B::ObjectPrototypeToLocaleString
                | B::ArrayPrototypeToLocaleString
                | B::ObjectPrototypeDefineGetter
                | B::ObjectPrototypeDefineSetter
                | B::ObjectPrototypeLookupGetter
                | B::ObjectPrototypeLookupSetter
                | B::ObjectPrototypeProtoGetter
                | B::ObjectPrototypeProtoSetter
                | B::RegExpPrototypeCompile
                | B::RegExpLegacyStaticGetter
                | B::RegExpLegacyStaticSetter
                // Dynamic code and Proxy.
                | B::EvalFunction
                | B::FunctionConstructor
                | B::ProxyConstructor
                | B::ProxyRevocable
                | B::ProxyRevoke
        )
}

fn is_cold_host_builtin(builtin: HostBuiltinId) -> bool {
    // Keep Print, ParseInt, and ParseFloat hot.
    matches!(
        builtin,
        HostBuiltinId::Gc
            | HostBuiltinId::AssertThrows
            | HostBuiltinId::IsConstructor
            | HostBuiltinId::CreateRealm
            | HostBuiltinId::RealmEvalScript
            | HostBuiltinId::CreateHTMLDDA
            | HostBuiltinId::GetAbstractModuleSource
            | HostBuiltinId::GeneratorFunctionConstructor
            | HostBuiltinId::AsyncFunctionConstructor
            | HostBuiltinId::AsyncGeneratorFunctionConstructor
            | HostBuiltinId::AsyncDisposableStackSyncDispose
            | HostBuiltinId::HTMLDDA
            | HostBuiltinId::DetachArrayBuffer
            | HostBuiltinId::AgentStart
            | HostBuiltinId::AgentBroadcast
            | HostBuiltinId::AgentReceiveBroadcast
            | HostBuiltinId::AgentReport
            | HostBuiltinId::AgentGetReport
            | HostBuiltinId::AgentSleep
            | HostBuiltinId::AgentMonotonicNow
            | HostBuiltinId::AgentLeaving
    )
}

fn is_cold(identity: &FunctionIdentity) -> bool {
    match identity {
        FunctionIdentity::RuntimeHelper(helper) => is_cold_runtime_helper(*helper),
        FunctionIdentity::StandardBuiltin(builtin)
        | FunctionIdentity::NativeLocalArgumentsAdapter(builtin) => {
            is_cold_standard_builtin(*builtin)
        }
        FunctionIdentity::HostBuiltin(builtin) => is_cold_host_builtin(*builtin),
        // The lowering pass appends this suffix to the compiler-generated
        // function id of a guard's proof-free twin. JS names do not select it.
        FunctionIdentity::Script { id, .. }
        | FunctionIdentity::BinaryNumericSource { id, .. }
        | FunctionIdentity::LocalArgumentsAdapter { id, .. } => id.ends_with("$builtin-fallback"),
        FunctionIdentity::BodyChunk { owner, .. } => owner.ends_with("$builtin-fallback"),
        FunctionIdentity::Main
        | FunctionIdentity::ProgramInitialize
        | FunctionIdentity::PreparedScript { .. }
        | FunctionIdentity::ProfileDump => false,
    }
}

/// Compaction rebinds the table in code order. Its surviving physical
/// indices already include the final function-import prefix.
pub(crate) fn append(bytes: &mut Vec<u8>, table: &ModuleFunctionTable) {
    let indices: Vec<_> = table
        .records()
        .iter()
        .filter(|row| is_cold(&row.identity))
        .map(|row| row.wasm_index)
        .collect();
    if indices.is_empty() {
        return;
    }
    let mut payload = vec![1];
    indices.as_slice().encode(&mut payload);
    CustomSection {
        name: SECTION_NAME.into(),
        data: payload.into(),
    }
    .append_to(bytes);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::function_entry::NativeLocalArgumentsBuiltin;

    #[test]
    fn native_local_arguments_builtins_remain_hot() {
        for native in NativeLocalArgumentsBuiltin::ALL {
            let builtin = native.builtin();
            assert!(
                !is_cold(&FunctionIdentity::StandardBuiltin(builtin)),
                "hot local-arguments builtin {builtin:?} was marked cold"
            );
            assert!(
                !is_cold(&FunctionIdentity::NativeLocalArgumentsAdapter(builtin)),
                "hot local-arguments adapter {builtin:?} was marked cold"
            );
        }
    }

    #[test]
    fn cold_builtin_and_helper_classification_preserves_hot_surface() {
        for builtin in [
            StandardBuiltinId::TemporalPlainDateConstructor,
            StandardBuiltinId::IntlDateTimeFormatConstructor,
            StandardBuiltinId::DatePrototypeToIsoString,
            StandardBuiltinId::DataViewPrototypeGetFloat16,
            StandardBuiltinId::BigIntConstructor,
            StandardBuiltinId::AtomicsLoad,
            StandardBuiltinId::ReflectApply,
            StandardBuiltinId::DisposableStackConstructor,
            StandardBuiltinId::AsyncDisposableStackConstructor,
            StandardBuiltinId::ShadowRealmConstructor,
            StandardBuiltinId::AbstractModuleSourceConstructor,
            StandardBuiltinId::WeakRefConstructor,
            StandardBuiltinId::FinalizationRegistryConstructor,
            StandardBuiltinId::WeakSetConstructor,
            StandardBuiltinId::GeneratorPrototypeNext,
            StandardBuiltinId::AsyncGeneratorPrototypeNext,
            StandardBuiltinId::IteratorPrototypeMap,
            StandardBuiltinId::Int32ArrayConstructor,
            StandardBuiltinId::Uint8ArrayFromBase64,
            StandardBuiltinId::StringPrototypeAnchor,
            StandardBuiltinId::ErrorPrototypeToString,
            StandardBuiltinId::DOMExceptionPrototypeNameGetter,
            StandardBuiltinId::RegExpPrototypeCompile,
        ] {
            assert!(
                is_cold(&FunctionIdentity::StandardBuiltin(builtin)),
                "{builtin:?} should be cold"
            );
        }

        for builtin in [
            StandardBuiltinId::ObjectKeys,
            StandardBuiltinId::ObjectGetOwnPropertyDescriptor,
            StandardBuiltinId::ArrayPrototypeMap,
            StandardBuiltinId::StringPrototypeSplit,
            StandardBuiltinId::MapPrototypeGet,
            StandardBuiltinId::SetPrototypeHas,
            StandardBuiltinId::WeakMapPrototypeGet,
            StandardBuiltinId::JsonParse,
            StandardBuiltinId::JsonStringify,
            StandardBuiltinId::PromisePrototypeThen,
            StandardBuiltinId::ArrayIteratorNext,
            StandardBuiltinId::StringIteratorNext,
            StandardBuiltinId::MapIteratorNext,
            StandardBuiltinId::SetIteratorNext,
            StandardBuiltinId::Uint8ArrayConstructor,
            StandardBuiltinId::DataViewConstructor,
            StandardBuiltinId::DataViewPrototypeGetUint32,
            StandardBuiltinId::DataViewPrototypeGetFloat64,
            StandardBuiltinId::TypedArrayPrototypeBufferGetter,
            StandardBuiltinId::TypedArrayPrototypeSubarray,
            StandardBuiltinId::TypedArrayPrototypeSet,
            StandardBuiltinId::TypedArrayPrototypeSlice,
            StandardBuiltinId::ArrayBufferIsView,
            StandardBuiltinId::RegExpPrototypeExec,
            StandardBuiltinId::RegExpPrototypeTest,
            StandardBuiltinId::ReadableStreamConstructor,
            StandardBuiltinId::TextEncoderPrototypeEncode,
            StandardBuiltinId::TextDecoderPrototypeDecode,
            StandardBuiltinId::AbortControllerConstructor,
            StandardBuiltinId::EventTargetPrototypeDispatchEvent,
        ] {
            assert!(
                !is_cold(&FunctionIdentity::StandardBuiltin(builtin)),
                "{builtin:?} should remain hot"
            );
        }

        for helper in [
            RuntimeHelperId::TemporalCalendarIdentifier,
            RuntimeHelperId::BigIntArithmetic,
            RuntimeHelperId::RealmEnsureTemporal,
            RuntimeHelperId::WithEnvironmentHasBinding,
            RuntimeHelperId::AsyncGeneratorStartBody,
            RuntimeHelperId::DecimalToBinary64,
            RuntimeHelperId::ProgramCheckpointRun,
            RuntimeHelperId::GlobalLexicalDeclarationCheck,
        ] {
            assert!(
                is_cold(&FunctionIdentity::RuntimeHelper(helper)),
                "{helper:?} should be cold"
            );
        }

        for helper in [
            RuntimeHelperId::ObjectRead,
            RuntimeHelperId::ObjectWrite,
            RuntimeHelperId::CachedPropertyRead,
            RuntimeHelperId::CachedPropertyAdd,
            RuntimeHelperId::StringConcat,
            RuntimeHelperId::StringGuardedSplit1,
            RuntimeHelperId::MapGetGuarded,
            RuntimeHelperId::MapSetGuarded,
            RuntimeHelperId::ForOfArrayAcquire,
            RuntimeHelperId::LocalCall1,
            RuntimeHelperId::LocalCall3,
            RuntimeHelperId::BoundLocalCall0,
            RuntimeHelperId::BoundLocalCall3,
            RuntimeHelperId::JsonParseEscapedString,
        ] {
            assert!(
                !is_cold(&FunctionIdentity::RuntimeHelper(helper)),
                "{helper:?} should remain hot"
            );
        }

        for host in [
            HostBuiltinId::Print,
            HostBuiltinId::ParseInt,
            HostBuiltinId::ParseFloat,
        ] {
            assert!(
                !is_cold(&FunctionIdentity::HostBuiltin(host)),
                "{host:?} should remain hot"
            );
        }
        for host in [
            HostBuiltinId::RealmEvalScript,
            HostBuiltinId::GeneratorFunctionConstructor,
            HostBuiltinId::AsyncFunctionConstructor,
            HostBuiltinId::AsyncGeneratorFunctionConstructor,
            HostBuiltinId::AsyncDisposableStackSyncDispose,
        ] {
            assert!(
                is_cold(&FunctionIdentity::HostBuiltin(host)),
                "{host:?} should be cold"
            );
        }
    }
}
