use crate::{Price, UnixMillis};
use vstd::prelude::*;

verus! {

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Right {
    Call,
    Put,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct OptionSymbol {
    /// Six ASCII bytes, padded on the right with spaces.
    pub root: [u8; 6],
    pub date: Date,
    pub right: Right,
    pub strike: Price,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum SymbolError {
    InvalidRoot,
    InvalidDate,
    InvalidRight,
    InvalidStrike,
    InvalidLength,
    InvalidClose,
}

pub open spec fn leap_spec(year: u16) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn leap(year: u16) -> (r: bool)
    ensures
        r == leap_spec(year),
{
    matches!(year % 4, 0) && (!matches!(year % 100, 0) || matches!(year % 400, 0))
}

pub open spec fn month_days(month: u8, leap: bool) -> int {
    match month {
        2 => if leap {
            29
        } else {
            28
        },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

pub open spec fn valid_date(date: Date) -> bool {
    1 <= date.year <= 9999 && 1 <= date.month <= 12 && 1 <= date.day <= month_days(
        date.month,
        leap_spec(date.year),
    )
}

fn date_valid(date: Date) -> (r: bool)
    ensures
        r == valid_date(date),
{
    let limit = match date.month {
        2 => if leap(date.year) {
            29
        } else {
            28
        },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    1 <= date.year && date.year <= 9999 && 1 <= date.month && date.month <= 12 && 1 <= date.day
        && date.day <= limit
}

pub open spec fn root_char(b: u8) -> bool {
    65 <= b <= 90 || 48 <= b <= 57
}

pub open spec fn valid_root(bytes: Seq<u8>) -> bool {
    bytes.len() == 6 && root_char(bytes[0]) && (forall|i: int|
        0 <= i < 6 ==> root_char(#[trigger] bytes[i]) || bytes[i] == 32) && (forall|i: int, j: int|
        0 <= i < j < 6 && #[trigger] bytes[i] == 32 ==> #[trigger] bytes[j] == 32)
}

fn root_valid(bytes: &[u8; 6]) -> (r: bool)
    ensures
        r == valid_root(bytes@),
{
    if !matches!(bytes[0], b'A'..=b'Z' | b'0'..=b'9') {
        return false;
    }
    let mut padding = false;
    let mut i = 0;
    while i < 6
        invariant
            i <= 6,
            root_char(bytes@[0]),
            padding == (exists|j: int| 0 <= j < i && #[trigger] bytes@[j] == 32),
            forall|j: int| 0 <= j < i ==> root_char(#[trigger] bytes@[j]) || bytes@[j] == 32,
            forall|a: int, b: int|
                0 <= a < b < i && #[trigger] bytes@[a] == 32 ==> #[trigger] bytes@[b] == 32,
        decreases 6 - i,
    {
        let byte = bytes[i];
        if byte == 32 {
            padding = true;
        } else if padding || !matches!(byte, b'A'..=b'Z' | b'0'..=b'9') {
            if padding {
                let ghost j = choose|j: int| 0 <= j < i && #[trigger] bytes@[j] == 32;
                assert(bytes@[j] == 32 && bytes@[i as int] != 32);
            }
            return false;
        }
        i += 1;
    }
    true
}

pub open spec fn same_root_spec(a: [u8; 6], b: [u8; 6]) -> bool {
    a@ =~= b@
}

pub fn same_root(a: [u8; 6], b: [u8; 6]) -> (r: bool)
    ensures
        r == same_root_spec(a, b),
{
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3] && a[4] == b[4] && a[5] == b[5]
}

pub open spec fn root_from_prefix(input: Seq<u8>, count: int) -> Seq<u8> {
    Seq::new(
        6,
        |i: int|
            if i < count {
                input[i]
            } else {
                32
            },
    )
}

fn read_root(input: &[u8], count: usize) -> (r: [u8; 6])
    requires
        count <= 6,
        count <= input.len(),
    ensures
        r@ =~= root_from_prefix(input@, count as int),
{
    let mut root = [32u8;6];
    let mut i = 0;
    while i < count
        invariant
            i <= count <= 6,
            count <= input.len(),
            forall|j: int|
                0 <= j < 6 ==> #[trigger] root@[j] == if j < i {
                    input@[j]
                } else {
                    32
                },
        decreases count - i,
    {
        root[i] = input[i];
        i += 1;
    }
    root
}

pub open spec fn digits(input: Seq<u8>) -> bool {
    forall|i: int| 0 <= i < input.len() ==> 48 <= #[trigger] input[i] <= 57
}

pub open spec fn decimal(input: Seq<u8>) -> nat
    decreases input.len(),
{
    if input.len() == 0 {
        0
    } else {
        10 * decimal(input.drop_last()) + ((input.last() as int - 48) as nat)
    }
}

pub open spec fn power10(n: nat) -> nat {
    if n == 0 {
        1
    } else if n == 1 {
        10
    } else if n == 2 {
        100
    } else if n == 3 {
        1_000
    } else if n == 4 {
        10_000
    } else if n == 5 {
        100_000
    } else if n == 6 {
        1_000_000
    } else if n == 7 {
        10_000_000
    } else {
        100_000_000
    }
}

fn read_decimal(input: &[u8], start: usize, len: usize) -> (r: Option<u32>)
    requires
        len <= 8,
        start + len <= input.len(),
    ensures
        r.is_some() == digits(input@.subrange(start as int, start + len)),
        r.is_some() ==> r.unwrap() == decimal(input@.subrange(start as int, start + len)),
        r.is_some() ==> r.unwrap() < power10(len as nat),
{
    let mut i = 0;
    let mut value = 0u32;
    while i < len
        invariant
            i <= len <= 8,
            start + len <= input.len(),
            value == decimal(input@.subrange(start as int, start + i)),
            digits(input@.subrange(start as int, start + i)),
            value < power10(i as nat),
        decreases len - i,
    {
        let byte = input[start + i];
        let digit = match byte.checked_sub(b'0') {
            Some(digit) if digit <= 9 => digit,
            _ => {
                assert(input@.subrange(start as int, start + len)[i as int] == byte);
                return None;
            },
        };
        assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7);
        assert(power10(i as nat) <= 10_000_000);
        let ghost extended = input@.subrange(start as int, start + i + 1);
        assert(extended.drop_last() =~= input@.subrange(start as int, start + i));
        value = value * 10 + digit as u32;
        i += 1;
    }
    Some(value)
}

pub open spec fn parse_osi_spec(input: Seq<u8>) -> Result<OptionSymbol, SymbolError> {
    if input.len() < 16 || input.len() > 21 {
        Err(SymbolError::InvalidLength)
    } else {
        let i = input.len() - 15;
        let root = root_from_prefix(input, i);
        let yy = input.subrange(i, i + 2);
        let mm = input.subrange(i + 2, i + 4);
        let dd = input.subrange(i + 4, i + 6);
        let strike = input.subrange(i + 7, i + 15);
        let date = Date {
            year: (2000 + decimal(yy)) as u16,
            month: decimal(mm) as u8,
            day: decimal(dd) as u8,
        };
        if !valid_root(root) || (i < 6 && input[i - 1] == 32) {
            Err(SymbolError::InvalidRoot)
        } else if !digits(yy) || !digits(mm) || !digits(dd) || !valid_date(date) {
            Err(SymbolError::InvalidDate)
        } else if input[i + 6] != 67 && input[i + 6] != 80 {
            Err(SymbolError::InvalidRight)
        } else if !digits(strike) {
            Err(SymbolError::InvalidStrike)
        } else {
            Ok(
                OptionSymbol {
                    root: choose|a: [u8; 6]| a@ =~= root,
                    date,
                    right: if input[i + 6] == 67 {
                        Right::Call
                    } else {
                        Right::Put
                    },
                    strike: (decimal(strike) * 10) as i64,
                },
            )
        }
    }
}

pub open spec fn symbol_eq(a: OptionSymbol, b: OptionSymbol) -> bool {
    same_root_spec(a.root, b.root) && a.date == b.date && a.right == b.right && a.strike == b.strike
}

pub open spec fn parse_matches(
    a: Result<OptionSymbol, SymbolError>,
    b: Result<OptionSymbol, SymbolError>,
) -> bool {
    match (a, b) {
        (Ok(a), Ok(b)) => symbol_eq(a, b),
        (Err(a), Err(b)) => a == b,
        _ => false,
    }
}

proof fn view_eq(a: [u8; 6], b: [u8; 6])
    requires
        a@ =~= b@,
    ensures
        a == b,
{
    assert(a =~= b);
}

/// Accept compact input or the canonical 21-byte padded input.
pub fn parse_osi(input: &[u8]) -> (out: Result<OptionSymbol, SymbolError>)
    ensures
        out == parse_osi_spec(input@),
{
    let n = input.len();
    if !matches!(n, 16..=21) {
        return Err(SymbolError::InvalidLength);
    }
    let i = n - 15;
    let root = read_root(input, i);
    if !root_valid(&root) || (i < 6 && input[i - 1] == 32) {
        return Err(SymbolError::InvalidRoot);
    }
    let Some(yy) = read_decimal(input, i, 2) else {
        return Err(SymbolError::InvalidDate);
    };
    let Some(mm) = read_decimal(input, i + 2, 2) else {
        return Err(SymbolError::InvalidDate);
    };
    let Some(dd) = read_decimal(input, i + 4, 2) else {
        return Err(SymbolError::InvalidDate);
    };
    let date = Date { year: 2000 + yy as u16, month: mm as u8, day: dd as u8 };
    if !date_valid(date) {
        return Err(SymbolError::InvalidDate);
    }
    let right = match input[i + 6] {
        67 => Right::Call,
        80 => Right::Put,
        _ => return Err(SymbolError::InvalidRight),
    };
    let Some(strike) = read_decimal(input, i + 7, 8) else {
        return Err(SymbolError::InvalidStrike);
    };
    proof {
        let selected = choose|a: [u8; 6]| a@ =~= root_from_prefix(input@, i as int);
        assert(exists|a: [u8; 6]| a@ =~= root_from_prefix(input@, i as int)) by {
            assert(root@ =~= root_from_prefix(input@, i as int));
        }
        view_eq(root, selected);
    }
    Ok(OptionSymbol { root, date, right, strike: strike as i64 * 10 })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum Settlement {
    Am,
    Pm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub enum ExerciseStyle {
    American,
    European,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Structural)]
pub struct RootInfo {
    pub settlement: Settlement,
    pub exercise: ExerciseStyle,
    pub cash_settled: bool,
    pub default_tick: Price,
    pub default_multiplier: u32,
}

pub open spec fn matches_root(root: [u8; 6], a: u8, b: u8, c: u8, d: u8) -> bool {
    root@[0] == a && root@[1] == b && root@[2] == c && root@[3] == d && root@[4] == 32 && root@[5]
        == 32
}

fn matches(root: [u8; 6], a: u8, b: u8, c: u8, d: u8) -> (r: bool)
    ensures
        r == matches_root(root, a, b, c, d),
{
    root[0] == a && root[1] == b && root[2] == c && root[3] == d && root[4] == 32 && root[5] == 32
}

pub open spec fn root_info_spec(root: [u8; 6]) -> RootInfo {
    let am = matches_root(root, 83, 80, 88, 32) || matches_root(root, 83, 80, 88, 79)
        || matches_root(root, 78, 68, 88, 32) || matches_root(root, 82, 85, 84, 32) || matches_root(
        root,
        86,
        73,
        88,
        32,
    ) || matches_root(root, 86, 73, 88, 87) || matches_root(root, 68, 74, 88, 32);
    let oex = matches_root(root, 79, 69, 88, 32);
    let nanos = root@[0] == 78 && root@[1] == 65 && root@[2] == 78 && root@[3] == 79 && root@[4]
        == 83 && root@[5] == 32;
    let cash = am || oex || nanos || matches_root(root, 83, 80, 88, 87) || matches_root(
        root,
        88,
        83,
        80,
        32,
    ) || matches_root(root, 78, 68, 88, 80) || matches_root(root, 82, 85, 84, 87);
    RootInfo {
        settlement: if am {
            Settlement::Am
        } else {
            Settlement::Pm
        },
        exercise: if cash && !oex {
            ExerciseStyle::European
        } else {
            ExerciseStyle::American
        },
        cash_settled: cash,
        default_tick: if cash {
            500
        } else {
            100
        },
        default_multiplier: if nanos {
            1
        } else {
            100
        },
    }
}

pub fn root_info(root: [u8; 6]) -> (r: Result<RootInfo, SymbolError>)
    ensures
        r == if valid_root(root@) {
            Ok(root_info_spec(root))
        } else {
            Err(SymbolError::InvalidRoot)
        },
{
    if !root_valid(&root) {
        return Err(SymbolError::InvalidRoot);
    }
    let am = matches(root, b'S', b'P', b'X', b' ') || matches(root, b'S', b'P', b'X', b'O')
        || matches(root, b'N', b'D', b'X', b' ') || matches(root, b'R', b'U', b'T', b' ')
        || matches(root, b'V', b'I', b'X', b' ') || matches(root, b'V', b'I', b'X', b'W')
        || matches(root, b'D', b'J', b'X', b' ');
    let oex = matches(root, b'O', b'E', b'X', b' ');
    let nanos = root[0] == b'N' && root[1] == b'A' && root[2] == b'N' && root[3] == b'O' && root[4]
        == b'S' && root[5] == b' ';
    let cash = am || oex || nanos || matches(root, b'S', b'P', b'X', b'W') || matches(
        root,
        b'X',
        b'S',
        b'P',
        b' ',
    ) || matches(root, b'N', b'D', b'X', b'P') || matches(root, b'R', b'U', b'T', b'W');
    Ok(
        RootInfo {
            settlement: if am {
                Settlement::Am
            } else {
                Settlement::Pm
            },
            exercise: if cash && !oex {
                ExerciseStyle::European
            } else {
                ExerciseStyle::American
            },
            cash_settled: cash,
            default_tick: if cash {
                500
            } else {
                100
            },
            default_multiplier: if nanos {
                1
            } else {
                100
            },
        },
    )
}

pub open spec fn month_start(month: u8) -> int {
    match month {
        2 => 31,
        3 => 59,
        4 => 90,
        5 => 120,
        6 => 151,
        7 => 181,
        8 => 212,
        9 => 243,
        10 => 273,
        11 => 304,
        12 => 334,
        _ => 0,
    }
}

pub open spec fn ordinal(date: Date) -> int {
    let y = date.year as int - 1;
    365 * y + y / 4 - y / 100 + y / 400 + month_start(date.month) + (if date.month > 2 && leap_spec(
        date.year,
    ) {
        1int
    } else {
        0int
    }) + date.day - 1
}

fn ordinal_day(date: Date) -> (r: i64)
    requires
        valid_date(date),
    ensures
        r == ordinal(date),
        0 <= r < 3_660_000,
{
    let y = date.year as i64 - 1;
    let m = match date.month {
        2 => 31,
        3 => 59,
        4 => 90,
        5 => 120,
        6 => 151,
        7 => 181,
        8 => 212,
        9 => 243,
        10 => 273,
        11 => 304,
        12 => 334,
        _ => 0,
    };
    let offset = if date.month > 2 && leap(date.year) {
        1
    } else {
        0
    };
    365 * y + y / 4 - y / 100 + y / 400 + m + offset + date.day as i64 - 1
}

pub open spec fn weekday(date: Date) -> int {
    (ordinal(date) + 1) % 7
}

pub open spec fn dst_spec(date: Date) -> bool {
    let march = Date { year: date.year, month: 3, day: 1 };
    let april = Date { year: date.year, month: 4, day: 1 };
    let october = Date { year: date.year, month: 10, day: 31 };
    let november = Date { year: date.year, month: 11, day: 1 };
    let start_month: int = if date.year >= 2007 {
        3
    } else {
        4
    };
    let start_day = if date.year >= 2007 {
        8 + (7 - weekday(march)) % 7
    } else {
        1 + (7 - weekday(april)) % 7
    };
    let end_month: int = if date.year >= 2007 {
        11
    } else {
        10
    };
    let end_day = if date.year >= 2007 {
        1 + (7 - weekday(november)) % 7
    } else {
        31 - weekday(october)
    };
    (date.month > start_month || (date.month == start_month && date.day >= start_day)) && (
    date.month < end_month || (date.month == end_month && date.day < end_day))
}

fn weekday_number(date: Date) -> (r: i64)
    requires
        valid_date(date),
    ensures
        r == weekday(date),
        0 <= r < 7,
{
    (ordinal_day(date) + 1) % 7
}

fn eastern_dst(date: Date) -> (r: bool)
    requires
        valid_date(date),
    ensures
        r == dst_spec(date),
{
    let year = date.year;
    let (start_month, start_day, end_month, end_day) = if year >= 2007 {
        let march = weekday_number(Date { year, month: 3, day: 1 });
        let november = weekday_number(Date { year, month: 11, day: 1 });
        (3, 8 + (7 - march) % 7, 11, 1 + (7 - november) % 7)
    } else {
        let april = weekday_number(Date { year, month: 4, day: 1 });
        let october = weekday_number(Date { year, month: 10, day: 31 });
        (4, 1 + (7 - april) % 7, 10, 31 - october)
    };
    (date.month > start_month || (date.month == start_month && date.day as i64 >= start_day)) && (
    date.month < end_month || (date.month == end_month && (date.day as i64) < end_day))
}

pub open spec fn close_minutes(settlement: Settlement, pm_close: Option<u16>) -> int {
    match (settlement, pm_close) {
        (Settlement::Am, _) => 570,
        (Settlement::Pm, Some(close)) => close as int,
        _ => 960,
    }
}

/// ET minutes after midnight for an exchange-confirmed PM close. Supported
/// market dates begin in 1987, when the first-Sunday-in-April rule began.
pub fn settlement_instant(date: Date, settlement: Settlement, pm_close: Option<u16>) -> (r: Result<
    UnixMillis,
    SymbolError,
>)
    ensures
        r == if !valid_date(date) || date.year < 1987 {
            Err(SymbolError::InvalidDate)
        } else if settlement == Settlement::Pm && !(570 <= close_minutes(settlement, pm_close)
            <= 960) {
            Err(SymbolError::InvalidClose)
        } else {
            Ok(
                ((ordinal(date) - 719_162) * 86_400_000 + (close_minutes(settlement, pm_close)
                    + if dst_spec(date) {
                    240int
                } else {
                    300int
                }) * 60_000) as i64,
            )
        },
{
    if !date_valid(date) || date.year < 1987 {
        return Err(SymbolError::InvalidDate);
    }
    let minute = match (settlement, pm_close) {
        (Settlement::Am, _) => 570,
        (Settlement::Pm, Some(close)) => close,
        _ => 960,
    };
    if !matches!(minute, 570..=960) {
        return Err(SymbolError::InvalidClose);
    }
    let offset = if eastern_dst(date) {
        240
    } else {
        300
    };
    Ok((ordinal_day(date) - 719_162) * 86_400_000 + (minute as i64 + offset) * 60_000)
}

pub open spec fn rounded_millis(strike: Price) -> int {
    strike / 10 + if strike % 10 >= 5 {
        1int
    } else {
        0int
    }
}

fn put_decimal(mut out: [u8; 21], start: usize, len: usize, value: u32) -> (r: [u8; 21])
    requires
        start + len <= 21,
        len <= 8,
        value < power10(len as nat),
    ensures
        digits(r@.subrange(start as int, start + len)),
        decimal(r@.subrange(start as int, start + len)) == value,
        forall|i: int| 0 <= i < 21 && !(start <= i < start + len) ==> #[trigger] r@[i] == out@[i],
    decreases len,
{
    if len == 0 {
        assert(out@.subrange(start as int, start as int) =~= Seq::<u8>::empty());
        return out;
    }
    let prefix = value / 10;
    let digit = value % 10;
    assert(power10(len as nat) == 10 * power10((len - 1) as nat));
    assert(prefix < power10((len - 1) as nat));
    out = put_decimal(out, start, len - 1, prefix);
    let ghost prior = out@;
    out[start + len - 1] = 48 + digit as u8;
    let ghost written = out@.subrange(start as int, start + len);
    assert(written.drop_last() =~= prior.subrange(start as int, start + len - 1));
    assert(written.last() == 48 + digit);
    assert forall|i: int| 0 <= i < written.len() implies 48 <= #[trigger] written[i] <= 57 by {
        if i < written.len() - 1 {
            assert(written[i] == written.drop_last()[i]);
        } else {
            assert(written[i] == written.last());
        }
    }
    assert(value == 10 * prefix + digit);
    out
}

/// Returns the canonical ASCII wire bytes. Strike is rounded to the nearest
/// thousandth of a point, with positive halfway values rounded upward.
pub fn format_osi(symbol: OptionSymbol) -> (out: Result<[u8; 21], SymbolError>)
    ensures
        out.is_ok() == (valid_root(symbol.root@) && valid_date(symbol.date) && 2000
            <= symbol.date.year <= 2099 && symbol.strike >= 0 && rounded_millis(symbol.strike)
            <= 99_999_999),
        out.is_ok() ==> parse_matches(
            parse_osi_spec(out.unwrap()@),
            Ok(
                OptionSymbol {
                    root: symbol.root,
                    date: symbol.date,
                    right: symbol.right,
                    strike: (rounded_millis(symbol.strike) * 10) as i64,
                },
            ),
        ),
        !valid_root(symbol.root@) ==> out == Err(SymbolError::InvalidRoot),
        valid_root(symbol.root@) && (!valid_date(symbol.date) || !(2000 <= symbol.date.year
            <= 2099)) ==> out == Err(SymbolError::InvalidDate),
        valid_root(symbol.root@) && valid_date(symbol.date) && 2000 <= symbol.date.year <= 2099 && (
        symbol.strike < 0 || rounded_millis(symbol.strike) > 99_999_999) ==> out == Err(
            SymbolError::InvalidStrike,
        ),
{
    if !root_valid(&symbol.root) {
        return Err(SymbolError::InvalidRoot);
    }
    if !date_valid(symbol.date) || symbol.date.year < 2000 || symbol.date.year > 2099 {
        return Err(SymbolError::InvalidDate);
    }
    if symbol.strike < 0 {
        return Err(SymbolError::InvalidStrike);
    }
    let strike = symbol.strike / 10 + if symbol.strike % 10 >= 5 {
        1
    } else {
        0
    };
    if strike > 99_999_999 {
        return Err(SymbolError::InvalidStrike);
    }
    let root = symbol.root;
    let base = [
        root[0],
        root[1],
        root[2],
        root[3],
        root[4],
        root[5],
        0,
        0,
        0,
        0,
        0,
        0,
        if symbol.right == Right::Call {
            b'C'
        } else {
            b'P'
        },
        0,
        0,
        0,
        0,
        0,
        0,
        0,
        0,
    ];
    let y = put_decimal(base, 6, 2, (symbol.date.year - 2000) as u32);
    let m = put_decimal(y, 8, 2, symbol.date.month as u32);
    let d = put_decimal(m, 10, 2, symbol.date.day as u32);
    let encoded = put_decimal(d, 13, 8, strike as u32);
    proof {
        assert(encoded@.subrange(6, 8) =~= y@.subrange(6, 8));
        assert(encoded@.subrange(8, 10) =~= m@.subrange(8, 10));
        assert(encoded@.subrange(10, 12) =~= d@.subrange(10, 12));
        assert(root_from_prefix(encoded@, 6) =~= root@);
        assert(exists|a: [u8; 6]| a@ =~= root_from_prefix(encoded@, 6)) by {
            assert(root@ =~= root_from_prefix(encoded@, 6));
        }
    }
    Ok(encoded)
}

} // verus!
