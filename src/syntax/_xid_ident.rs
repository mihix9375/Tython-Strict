//! Zero-dependency Python 3.13 (PEP 3131) Unicode identifier predicates (incl. `・` U+30FB).

/// Return `true` if `ch` is in Unicode `Other_ID_Start` (PEP 3131 / Unicode 15.1).
fn is_other_id_start(ch: char) -> bool
{
    matches!(ch, '\u{1885}'..='\u{1886}' | '\u{2118}' | '\u{212E}' | '\u{309B}'..='\u{309C}')
}

/// Return `true` if `ch` is in Unicode `Other_ID_Continue` (incl. U+00B7, U+0387, U+30FB `・`, U+FF65).
fn is_other_id_continue(ch: char) -> bool
{
    matches!(
        ch,
        '\u{00B7}' | '\u{0387}' | '\u{1369}'..='\u{1371}' | '\u{19DA}' | '\u{200C}'..='\u{200D}'
            | '\u{30FB}' | '\u{FF65}'
    )
}

/// Return `true` if `ch` is a common Unicode combining/spacing mark or connector punctuation (`Mn`/`Mc`/`Pc`).
fn is_mark_or_connector(ch: char) -> bool
{
    matches!(
        ch,
        '\u{0300}'..='\u{036F}' | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}'
            | '\u{05BF}' | '\u{05C1}'..='\u{05C2}' | '\u{05C4}'..='\u{05C5}' | '\u{05C7}'
            | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{06D6}'..='\u{06DC}'
            | '\u{0900}'..='\u{0903}' | '\u{093A}'..='\u{094F}' | '\u{0951}'..='\u{0957}'
            | '\u{0962}'..='\u{0963}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
            | '\u{203F}'..='\u{2040}' | '\u{2054}' | '\u{20D0}'..='\u{20FF}'
            | '\u{302A}'..='\u{302F}' | '\u{3099}'..='\u{309A}'
            | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}'
            | '\u{FE33}'..='\u{FE34}' | '\u{FE4D}'..='\u{FE4F}' | '\u{FF3F}'
    )
}

/// Return `true` if `ch` may start a Python identifier.
pub(super) fn is_ident_start(ch: char) -> bool
{
    ch == '_' || ch.is_alphabetic() || is_other_id_start(ch)
}

/// Return `true` if `ch` may continue a Python identifier (note: NFKC `・` is valid in CPython 3.13).
pub(super) fn is_ident_continue(ch: char) -> bool
{
    is_ident_start(ch) || ch.is_numeric() || is_other_id_continue(ch) || is_mark_or_connector(ch)
}
