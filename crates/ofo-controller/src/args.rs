//! Owned capability argument representation and conversions for `ofo-catalog` and `ofo-proto`.

use ofo_catalog::{ArgValue, CapabilityDef, CatalogError};
use ofo_proto::pb;

/// Owned argument value produced by intent parsing and clarification slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedArgValue {
    Str(String),
    Int(i64),
    Bool(bool),
    Bytes(Vec<u8>),
}

impl OwnedArgValue {
    /// Borrows this value as an [`ArgValue`] for `ofo-catalog` validation.
    pub fn as_catalog_value(&self) -> ArgValue<'_> {
        match self {
            Self::Str(s) => ArgValue::Str(s.as_str()),
            Self::Int(n) => ArgValue::Int(*n),
            Self::Bool(b) => ArgValue::Bool(*b),
            Self::Bytes(b) => ArgValue::Bytes(b.as_slice()),
        }
    }

    /// Converts this value into a Protobuf `pb::arg::Value`.
    pub fn to_proto_value(&self) -> pb::arg::Value {
        match self {
            Self::Str(s) => pb::arg::Value::StringValue(s.clone()),
            Self::Int(n) => pb::arg::Value::IntValue(*n),
            Self::Bool(b) => pb::arg::Value::BoolValue(*b),
            Self::Bytes(b) => pb::arg::Value::BytesValue(b.clone()),
        }
    }
}

/// Named owned capability argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedArg {
    pub name: String,
    pub value: OwnedArgValue,
}

impl OwnedArg {
    pub fn str(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: OwnedArgValue::Str(value.into()),
        }
    }

    pub fn int(name: impl Into<String>, value: i64) -> Self {
        Self {
            name: name.into(),
            value: OwnedArgValue::Int(value),
        }
    }

    pub fn bool(name: impl Into<String>, value: bool) -> Self {
        Self {
            name: name.into(),
            value: OwnedArgValue::Bool(value),
        }
    }

    pub fn bytes(name: impl Into<String>, value: Vec<u8>) -> Self {
        Self {
            name: name.into(),
            value: OwnedArgValue::Bytes(value),
        }
    }

    /// Converts this argument into a wire [`pb::Arg`].
    pub fn to_proto(&self) -> pb::Arg {
        pb::Arg {
            name: self.name.clone(),
            value: Some(self.value.to_proto_value()),
        }
    }
}

/// Validates an owned argument slice against a built-in [`CapabilityDef`].
pub fn validate_owned_args(def: &CapabilityDef, args: &[OwnedArg]) -> Result<(), CatalogError> {
    let borrowed: Vec<(&str, ArgValue<'_>)> = args
        .iter()
        .map(|arg| (arg.name.as_str(), arg.value.as_catalog_value()))
        .collect();
    def.validate_args(&borrowed)
}

/// Helper to look up a string argument by name.
pub fn find_str_arg<'a>(args: &'a [OwnedArg], name: &str) -> Option<&'a str> {
    args.iter().find_map(|arg| {
        if arg.name == name
            && let OwnedArgValue::Str(s) = &arg.value
        {
            Some(s.as_str())
        } else {
            None
        }
    })
}

/// Helper to look up an integer argument by name.
pub fn find_int_arg(args: &[OwnedArg], name: &str) -> Option<i64> {
    args.iter().find_map(|arg| {
        if arg.name == name
            && let OwnedArgValue::Int(v) = arg.value
        {
            Some(v)
        } else {
            None
        }
    })
}

/// Helper to look up a boolean argument by name.
pub fn find_bool_arg(args: &[OwnedArg], name: &str) -> Option<bool> {
    args.iter().find_map(|arg| {
        if arg.name == name
            && let OwnedArgValue::Bool(v) = arg.value
        {
            Some(v)
        } else {
            None
        }
    })
}
