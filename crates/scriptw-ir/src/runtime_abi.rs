//! Value and completion tags shared by the compiler and native host.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EcmaLanguageType {
    Undefined,
    Null,
    Boolean,
    String,
    Symbol,
    Number,
    BigInt,
    Object,
}

impl EcmaLanguageType {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Undefined => "Undefined",
            Self::Null => "Null",
            Self::Boolean => "Boolean",
            Self::String => "String",
            Self::Symbol => "Symbol",
            Self::Number => "Number",
            Self::BigInt => "BigInt",
            Self::Object => "Object",
        }
    }

    pub const fn is_primitive(self) -> bool {
        match self {
            Self::Undefined
            | Self::Null
            | Self::Boolean
            | Self::String
            | Self::Symbol
            | Self::Number
            | Self::BigInt => true,
            Self::Object => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    Undefined,
    Null,
    Boolean,
    Number,
    String,
    Symbol,
    Object,
    Array,
    Function,
    Arguments,
    BigInt,
    Dynamic,
}

impl ValueKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Undefined => "undefined",
            Self::Null => "null",
            Self::Boolean => "boolean",
            Self::Number => "number",
            Self::String => "string",
            Self::Symbol => "symbol",
            Self::Object => "object",
            Self::Array => "array",
            Self::Function => "function",
            Self::Arguments => "arguments",
            Self::BigInt => "bigint",
            Self::Dynamic => "dynamic",
        }
    }

    pub const fn known_ecmascript_type(self) -> Option<EcmaLanguageType> {
        match self {
            Self::Undefined => Some(EcmaLanguageType::Undefined),
            Self::Null => Some(EcmaLanguageType::Null),
            Self::Boolean => Some(EcmaLanguageType::Boolean),
            Self::Number => Some(EcmaLanguageType::Number),
            Self::String => Some(EcmaLanguageType::String),
            Self::Symbol => Some(EcmaLanguageType::Symbol),
            Self::BigInt => Some(EcmaLanguageType::BigInt),
            Self::Object | Self::Array | Self::Function | Self::Arguments => {
                Some(EcmaLanguageType::Object)
            }
            Self::Dynamic => None,
        }
    }

    pub const fn tag(self) -> i32 {
        match self {
            Self::Undefined => 0,
            Self::Null => 1,
            Self::Boolean => 2,
            Self::Number => 3,
            Self::String => 4,
            Self::Symbol => 5,
            Self::Object => 6,
            Self::Array => 7,
            Self::Function => 8,
            Self::Arguments => 9,
            Self::BigInt => 10,
            Self::Dynamic => 11,
        }
    }

    pub const fn from_tag(tag: i32) -> Option<Self> {
        match tag {
            0 => Some(Self::Undefined),
            1 => Some(Self::Null),
            2 => Some(Self::Boolean),
            3 => Some(Self::Number),
            4 => Some(Self::String),
            5 => Some(Self::Symbol),
            6 => Some(Self::Object),
            7 => Some(Self::Array),
            8 => Some(Self::Function),
            9 => Some(Self::Arguments),
            10 => Some(Self::BigInt),
            _ => None,
        }
    }
}

macro_rules! completion_kinds {
    ($(
        $variant:ident => {
            name: $name:literal,
            code: $code:literal,
            carries_value: $carries_value:literal,
            carries_target: $carries_target:literal,
        }
    );+ $(;)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum CompletionKindIr {
            $( $variant, )+
        }

        impl CompletionKindIr {
            pub const ALL: &'static [Self] = &[ $( Self::$variant, )+ ];

            pub const fn name(self) -> &'static str {
                match self {
                    $( Self::$variant => $name, )+
                }
            }

            pub const fn abi_code(self) -> i64 {
                match self {
                    $( Self::$variant => $code, )+
                }
            }

            pub const fn carries_value(self) -> bool {
                match self {
                    $( Self::$variant => $carries_value, )+
                }
            }

            pub const fn carries_target(self) -> bool {
                match self {
                    $( Self::$variant => $carries_target, )+
                }
            }
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct CompletionAbiSlot(CompletionKindIr);

        impl CompletionAbiSlot {
            const fn new(kind: CompletionKindIr) -> Self {
                Self(kind)
            }

            pub const fn kind(self) -> CompletionKindIr {
                self.0
            }

            pub const fn name(self) -> &'static str {
                self.0.name()
            }

            pub const fn code(self) -> i64 {
                self.0.abi_code()
            }

            pub const fn carries_value(self) -> bool {
                self.0.carries_value()
            }

            pub const fn carries_target(self) -> bool {
                self.0.carries_target()
            }
        }

        pub const COMPLETION_ABI_SLOTS: &[CompletionAbiSlot] = &[
            $( completion_abi_slot(CompletionKindIr::$variant), )+
        ];

        pub const fn completion_abi_slot(kind: CompletionKindIr) -> CompletionAbiSlot {
            CompletionAbiSlot::new(kind)
        }

        const _: () = {
            let mut index = 0;
            while index < CompletionKindIr::ALL.len() {
                assert!(CompletionKindIr::ALL[index].abi_code() == index as i64);
                index += 1;
            }
        };
    };
}

completion_kinds! {
    Normal => {
        name: "normal",
        code: 0,
        carries_value: true,
        carries_target: false,
    };
    Throw => {
        name: "throw",
        code: 1,
        carries_value: true,
        carries_target: false,
    };
    Return => {
        name: "return",
        code: 2,
        carries_value: true,
        carries_target: false,
    };
    Break => {
        name: "break",
        code: 3,
        carries_value: true,
        carries_target: true,
    };
    Continue => {
        name: "continue",
        code: 4,
        carries_value: true,
        carries_target: true,
    };
    Empty => {
        name: "empty",
        code: 5,
        carries_value: false,
        carries_target: false,
    };
}

pub fn completion_abi_slots() -> &'static [CompletionAbiSlot] {
    COMPLETION_ABI_SLOTS
}
