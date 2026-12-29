//! `@dataclass` alias tracking, synthesis, validation, and `replace()` checking.

pub(crate) mod aliases;
pub(crate) mod check;
pub(crate) mod synth;

pub(crate) use aliases::{has_dc_flag_false, is_dc_dec, is_frozen_dc, DcAliases};
pub(crate) use check::{check_dataclass_replace, collect_compared_dc_fields, extract_match_args, parse_dc_field};
pub(crate) use synth::{refresh_class_bases, refresh_cls_for_order, synthesize_dataclass};
