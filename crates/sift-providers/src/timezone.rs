//! World clock & time-zone conversions (`time in Tokyo`, `10am PST in Tokyo`,
//! `3pm London in Tokyo`, `what time is it in New York`) using chrono-tz (DST-correct).

use chrono::{
    DateTime, Datelike, Duration, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, NaiveTime,
    Offset, TimeZone, Timelike, Utc, Weekday,
};
use chrono_tz::{OffsetName, Tz};
use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::util::{encode_payload, locale_region};

pub const PROVIDER_ID: &str = "timezone";

struct Place {
    name: &'static str,
    tz: &'static str,
    aliases: &'static [&'static str],
}

static PLACES: &[Place] = &[
    Place {
        name: "Tokyo",
        tz: "Asia/Tokyo",
        aliases: &["tokyo", "japan", "osaka", "kyoto", "yokohama", "nagoya"],
    },
    Place {
        name: "Seoul",
        tz: "Asia/Seoul",
        aliases: &["seoul", "south korea", "korea"],
    },
    Place {
        name: "Beijing",
        tz: "Asia/Shanghai",
        aliases: &[
            "beijing",
            "shanghai",
            "china",
            "shenzhen",
            "guangzhou",
            "peking",
        ],
    },
    Place {
        name: "Hong Kong",
        tz: "Asia/Hong_Kong",
        aliases: &["hong kong", "hongkong"],
    },
    Place {
        name: "Taipei",
        tz: "Asia/Taipei",
        aliases: &["taipei", "taiwan"],
    },
    Place {
        name: "Singapore",
        tz: "Asia/Singapore",
        aliases: &["singapore", "sg"],
    },
    Place {
        name: "Kuala Lumpur",
        tz: "Asia/Kuala_Lumpur",
        aliases: &["kuala lumpur", "malaysia", "kl"],
    },
    Place {
        name: "Jakarta",
        tz: "Asia/Jakarta",
        aliases: &["jakarta", "indonesia", "bali"],
    },
    Place {
        name: "Bangkok",
        tz: "Asia/Bangkok",
        aliases: &["bangkok", "thailand", "phuket"],
    },
    Place {
        name: "Manila",
        tz: "Asia/Manila",
        aliases: &["manila", "philippines"],
    },
    Place {
        name: "Hanoi",
        tz: "Asia/Ho_Chi_Minh",
        aliases: &["hanoi", "ho chi minh", "saigon", "vietnam"],
    },
    Place {
        name: "Mumbai",
        tz: "Asia/Kolkata",
        aliases: &[
            "mumbai",
            "bombay",
            "delhi",
            "new delhi",
            "bangalore",
            "bengaluru",
            "kolkata",
            "calcutta",
            "chennai",
            "hyderabad",
            "india",
        ],
    },
    Place {
        name: "Karachi",
        tz: "Asia/Karachi",
        aliases: &["karachi", "lahore", "islamabad", "pakistan"],
    },
    Place {
        name: "Dhaka",
        tz: "Asia/Dhaka",
        aliases: &["dhaka", "bangladesh"],
    },
    Place {
        name: "Kathmandu",
        tz: "Asia/Kathmandu",
        aliases: &["kathmandu", "nepal"],
    },
    Place {
        name: "Dubai",
        tz: "Asia/Dubai",
        aliases: &[
            "dubai",
            "abu dhabi",
            "uae",
            "emirates",
            "united arab emirates",
        ],
    },
    Place {
        name: "Riyadh",
        tz: "Asia/Riyadh",
        aliases: &["riyadh", "saudi arabia", "jeddah"],
    },
    Place {
        name: "Doha",
        tz: "Asia/Qatar",
        aliases: &["doha", "qatar"],
    },
    Place {
        name: "Kuwait City",
        tz: "Asia/Kuwait",
        aliases: &["kuwait", "kuwait city"],
    },
    Place {
        name: "Tehran",
        tz: "Asia/Tehran",
        aliases: &["tehran", "iran"],
    },
    Place {
        name: "Jerusalem",
        tz: "Asia/Jerusalem",
        aliases: &[
            "jerusalem",
            "israel",
            "tel aviv",
            "haifa",
            "beersheba",
            "eilat",
        ],
    },
    Place {
        name: "Tel Aviv",
        tz: "Asia/Jerusalem",
        aliases: &["tel aviv", "telaviv", "tlv"],
    },
    Place {
        name: "Istanbul",
        tz: "Europe/Istanbul",
        aliases: &["istanbul", "turkey", "ankara", "türkiye"],
    },
    Place {
        name: "Moscow",
        tz: "Europe/Moscow",
        aliases: &["moscow", "russia", "st petersburg"],
    },
    Place {
        name: "Kyiv",
        tz: "Europe/Kyiv",
        aliases: &["kyiv", "kiev", "ukraine"],
    },
    Place {
        name: "Athens",
        tz: "Europe/Athens",
        aliases: &["athens", "greece"],
    },
    Place {
        name: "Bucharest",
        tz: "Europe/Bucharest",
        aliases: &["bucharest", "romania"],
    },
    Place {
        name: "Helsinki",
        tz: "Europe/Helsinki",
        aliases: &["helsinki", "finland"],
    },
    Place {
        name: "Kyiv",
        tz: "Europe/Kyiv",
        aliases: &[],
    },
    Place {
        name: "Warsaw",
        tz: "Europe/Warsaw",
        aliases: &["warsaw", "poland", "krakow"],
    },
    Place {
        name: "Prague",
        tz: "Europe/Prague",
        aliases: &["prague", "czech republic", "czechia"],
    },
    Place {
        name: "Vienna",
        tz: "Europe/Vienna",
        aliases: &["vienna", "austria"],
    },
    Place {
        name: "Budapest",
        tz: "Europe/Budapest",
        aliases: &["budapest", "hungary"],
    },
    Place {
        name: "Berlin",
        tz: "Europe/Berlin",
        aliases: &[
            "berlin",
            "germany",
            "munich",
            "frankfurt",
            "hamburg",
            "cologne",
        ],
    },
    Place {
        name: "Zurich",
        tz: "Europe/Zurich",
        aliases: &["zurich", "zürich", "switzerland", "geneva", "basel"],
    },
    Place {
        name: "Amsterdam",
        tz: "Europe/Amsterdam",
        aliases: &["amsterdam", "netherlands", "holland", "rotterdam"],
    },
    Place {
        name: "Brussels",
        tz: "Europe/Brussels",
        aliases: &["brussels", "belgium"],
    },
    Place {
        name: "Paris",
        tz: "Europe/Paris",
        aliases: &["paris", "france", "marseille", "lyon", "nice"],
    },
    Place {
        name: "Madrid",
        tz: "Europe/Madrid",
        aliases: &["madrid", "spain", "barcelona", "seville"],
    },
    Place {
        name: "Lisbon",
        tz: "Europe/Lisbon",
        aliases: &["lisbon", "portugal", "porto"],
    },
    Place {
        name: "Rome",
        tz: "Europe/Rome",
        aliases: &["rome", "italy", "milan", "milan", "florence", "naples"],
    },
    Place {
        name: "Stockholm",
        tz: "Europe/Stockholm",
        aliases: &["stockholm", "sweden"],
    },
    Place {
        name: "Oslo",
        tz: "Europe/Oslo",
        aliases: &["oslo", "norway"],
    },
    Place {
        name: "Copenhagen",
        tz: "Europe/Copenhagen",
        aliases: &["copenhagen", "denmark"],
    },
    Place {
        name: "Reykjavik",
        tz: "Atlantic/Reykjavik",
        aliases: &["reykjavik", "iceland"],
    },
    Place {
        name: "London",
        tz: "Europe/London",
        aliases: &[
            "london",
            "uk",
            "united kingdom",
            "england",
            "britain",
            "great britain",
            "manchester",
            "edinburgh",
            "glasgow",
        ],
    },
    Place {
        name: "Dublin",
        tz: "Europe/Dublin",
        aliases: &["dublin", "ireland"],
    },
    Place {
        name: "Cairo",
        tz: "Africa/Cairo",
        aliases: &["cairo", "egypt"],
    },
    Place {
        name: "Casablanca",
        tz: "Africa/Casablanca",
        aliases: &["casablanca", "morocco"],
    },
    Place {
        name: "Lagos",
        tz: "Africa/Lagos",
        aliases: &["lagos", "nigeria"],
    },
    Place {
        name: "Nairobi",
        tz: "Africa/Nairobi",
        aliases: &["nairobi", "kenya"],
    },
    Place {
        name: "Johannesburg",
        tz: "Africa/Johannesburg",
        aliases: &["johannesburg", "cape town", "south africa"],
    },
    Place {
        name: "New York",
        tz: "America/New_York",
        aliases: &[
            "new york",
            "new york city",
            "nyc",
            "boston",
            "washington",
            "washington dc",
            "miami",
            "atlanta",
            "philadelphia",
            "east coast",
            "est",
            "edt",
        ],
    },
    Place {
        name: "Los Angeles",
        tz: "America/Los_Angeles",
        aliases: &[
            "los angeles",
            "la",
            "san francisco",
            "seattle",
            "san diego",
            "las vegas",
            "portland",
            "california",
            "west coast",
            "silicon valley",
            "pst",
            "pdt",
        ],
    },
    Place {
        name: "Chicago",
        tz: "America/Chicago",
        aliases: &[
            "chicago", "houston", "dallas", "austin", "denver", "midwest", "texas", "cst", "cdt",
        ],
    },
    Place {
        name: "Phoenix",
        tz: "America/Phoenix",
        aliases: &["phoenix", "arizona", "tucson"],
    },
    Place {
        name: "Anchorage",
        tz: "America/Anchorage",
        aliases: &["anchorage", "alaska"],
    },
    Place {
        name: "Honolulu",
        tz: "Pacific/Honolulu",
        aliases: &["honolulu", "hawaii", "hst"],
    },
    Place {
        name: "Toronto",
        tz: "America/Toronto",
        aliases: &[
            "toronto", "ottawa", "montreal", "canada", "ontario", "quebec",
        ],
    },
    Place {
        name: "Vancouver",
        tz: "America/Vancouver",
        aliases: &["vancouver", "calgary", "edmonton", "british columbia"],
    },
    Place {
        name: "Winnipeg",
        tz: "America/Winnipeg",
        aliases: &["winnipeg", "manitoba"],
    },
    Place {
        name: "Mexico City",
        tz: "America/Mexico_City",
        aliases: &["mexico city", "mexico", "guadalajara", "monterrey"],
    },
    Place {
        name: "São Paulo",
        tz: "America/Sao_Paulo",
        aliases: &[
            "sao paulo",
            "são paulo",
            "rio de janeiro",
            "rio",
            "brazil",
            "brasil",
            "brasilia",
        ],
    },
    Place {
        name: "Buenos Aires",
        tz: "America/Argentina/Buenos_Aires",
        aliases: &["buenos aires", "argentina"],
    },
    Place {
        name: "Santiago",
        tz: "America/Santiago",
        aliases: &["santiago", "chile"],
    },
    Place {
        name: "Lima",
        tz: "America/Lima",
        aliases: &["lima", "peru"],
    },
    Place {
        name: "Bogotá",
        tz: "America/Bogota",
        aliases: &["bogota", "bogotá", "colombia"],
    },
    Place {
        name: "Caracas",
        tz: "America/Caracas",
        aliases: &["caracas", "venezuela"],
    },
    Place {
        name: "Sydney",
        tz: "Australia/Sydney",
        aliases: &["sydney", "canberra", "australia", "new south wales"],
    },
    Place {
        name: "Melbourne",
        tz: "Australia/Melbourne",
        aliases: &["melbourne", "victoria"],
    },
    Place {
        name: "Brisbane",
        tz: "Australia/Brisbane",
        aliases: &["brisbane", "queensland", "gold coast"],
    },
    Place {
        name: "Perth",
        tz: "Australia/Perth",
        aliases: &["perth", "western australia"],
    },
    Place {
        name: "Adelaide",
        tz: "Australia/Adelaide",
        aliases: &["adelaide", "south australia"],
    },
    Place {
        name: "Auckland",
        tz: "Pacific/Auckland",
        aliases: &["auckland", "wellington", "new zealand", "nz"],
    },
    Place {
        name: "Fiji",
        tz: "Pacific/Fiji",
        aliases: &["fiji", "suva"],
    },
    Place {
        name: "Honolulu",
        tz: "Pacific/Honolulu",
        aliases: &[],
    },
    Place {
        name: "UTC",
        tz: "UTC",
        aliases: &["utc", "gmt", "zulu"],
    },
];

fn find_place(text: &str) -> Option<&'static Place> {
    let normalized = text
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | ',' | '?' | '!'))
        .trim_start_matches("the ")
        .to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    PLACES.iter().find(|place| {
        place.name.eq_ignore_ascii_case(&normalized)
            || place
                .aliases
                .iter()
                .any(|a| a.eq_ignore_ascii_case(&normalized))
    })
}

fn abbreviation_to_tz(abbr: &str) -> Option<(Tz, String)> {
    let upper = abbr.trim().trim_matches('.').to_uppercase();
    if upper.is_empty() {
        return None;
    }
    let tz = match upper.as_str() {
        "UTC" | "GMT" | "Z" | "ZULU" => Tz::UTC,
        "PST" | "PDT" | "PT" => Tz::America__Los_Angeles,
        "MST" | "MDT" | "MT" => Tz::America__Denver,
        "CST" | "CDT" | "CT" => Tz::America__Chicago,
        "EST" | "EDT" | "ET" => Tz::America__New_York,
        "AKST" | "AKDT" => Tz::America__Anchorage,
        "HST" => Tz::Pacific__Honolulu,
        "AST" | "ADT" => Tz::America__Halifax,
        "BST" => Tz::Europe__London,
        "WET" | "WEST" => Tz::Europe__Lisbon,
        "CET" | "CEST" => Tz::Europe__Paris,
        "EET" | "EEST" => Tz::Europe__Athens,
        "MSK" => Tz::Europe__Moscow,
        "JST" => Tz::Asia__Tokyo,
        "KST" => Tz::Asia__Seoul,
        "SGT" => Tz::Asia__Singapore,
        "HKT" => Tz::Asia__Hong_Kong,
        "AEST" | "AEDT" => Tz::Australia__Sydney,
        "ACST" | "ACDT" => Tz::Australia__Adelaide,
        "AWST" => Tz::Australia__Perth,
        "NZST" | "NZDT" => Tz::Pacific__Auckland,
        "BRT" | "BRST" => Tz::America__Sao_Paulo,
        "ART" => Tz::America__Argentina__Buenos_Aires,
        "CLT" => Tz::America__Santiago,
        "PKT" => Tz::Asia__Karachi,
        "GST" => Tz::Asia__Dubai,
        "WIB" => Tz::Asia__Jakarta,
        "PHT" => Tz::Asia__Manila,
        "ICT" => Tz::Asia__Bangkok,
        "EAT" => Tz::Africa__Nairobi,
        "CAT" => Tz::Africa__Harare,
        "WAT" => Tz::Africa__Lagos,
        "SAST" => Tz::Africa__Johannesburg,
        "IST" => {
            let region = locale_region();
            let (tz, label) = match region.as_str() {
                "IL" => (Tz::Asia__Jerusalem, "IST (Israel)"),
                "IE" => (Tz::Europe__Dublin, "IST (Ireland)"),
                "IN" | "PK" | "BD" | "LK" => (Tz::Asia__Kolkata, "IST (India)"),
                _ => (Tz::Asia__Kolkata, "IST (India)"),
            };
            return Some((tz, label.to_string()));
        }
        _ => return None,
    };
    Some((tz, upper))
}

fn parse_utc_offset(token: &str) -> Option<FixedOffset> {
    let upper = token.trim().to_uppercase();
    let rest = upper
        .strip_prefix("UTC")
        .or_else(|| upper.strip_prefix("GMT"))?;
    let (sign, digits) = if let Some(r) = rest.strip_prefix('+') {
        (1, r)
    } else if let Some(r) = rest.strip_prefix('-') {
        (-1, r)
    } else {
        return None;
    };
    let (hours, minutes) = match digits.split_once(':') {
        Some((h, m)) => (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?),
        None if !digits.is_empty() && digits.len() <= 2 => (digits.parse::<i32>().ok()?, 0),
        None => return None,
    };
    if hours > 14 || minutes >= 60 {
        return None;
    }
    FixedOffset::east_opt(sign * (hours * 3600 + minutes * 60))
}

#[derive(Clone)]
enum ZoneSpec {
    Tz { tz: Tz, name: String },
    Fixed { offset: FixedOffset, name: String },
}

impl ZoneSpec {
    fn to_utc(&self, naive: NaiveDateTime) -> Option<DateTime<Utc>> {
        match self {
            ZoneSpec::Tz { tz, .. } => match tz.from_local_datetime(&naive) {
                LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
                LocalResult::Ambiguous(a, _) => Some(a.with_timezone(&Utc)),
                LocalResult::None => None,
            },
            ZoneSpec::Fixed { offset, .. } => offset
                .from_local_datetime(&naive)
                .single()
                .map(|dt| dt.with_timezone(&Utc)),
        }
    }

    fn display(&self, utc: DateTime<Utc>) -> DisplayTime {
        match self {
            ZoneSpec::Tz { tz, name } => {
                let dt = utc.with_timezone(tz);
                let abbr = dt
                    .offset()
                    .abbreviation()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| tz.name().to_string());
                DisplayTime {
                    local: dt.naive_local(),
                    abbr,
                    offset_minutes: dt.offset().fix().local_minus_utc() / 60,
                    zone_name: tz.name().to_string(),
                    name: name.clone(),
                }
            }
            ZoneSpec::Fixed { offset, name } => {
                let dt = utc.with_timezone(offset);
                DisplayTime {
                    local: dt.naive_local(),
                    abbr: name.clone(),
                    offset_minutes: offset.local_minus_utc() / 60,
                    zone_name: name.clone(),
                    name: name.clone(),
                }
            }
        }
    }
}

struct DisplayTime {
    local: NaiveDateTime,
    abbr: String,
    offset_minutes: i32,
    zone_name: String,
    name: String,
}

impl DisplayTime {
    fn hhmm(&self) -> String {
        format!("{:02}:{:02}", self.local.hour(), self.local.minute())
    }

    fn date_text(&self) -> String {
        let d = self.local.date();
        format!(
            "{} {} {}",
            weekday_name(d.weekday()),
            d.day(),
            month_name(d.month())
        )
    }

    fn full_date_text(&self) -> String {
        let d = self.local.date();
        format!(
            "{} {} {} {}",
            weekday_name(d.weekday()),
            d.day(),
            month_name(d.month()),
            d.year()
        )
    }

    fn utc_offset_text(&self) -> String {
        let sign = if self.offset_minutes < 0 { '-' } else { '+' };
        let mins = self.offset_minutes.abs();
        format!("UTC{}{:02}:{:02}", sign, mins / 60, mins % 60)
    }
}

fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        _ => "Dec",
    }
}

/// Resolve a place name, abbreviation, IANA name or `UTC+N` offset into a zone spec.
fn resolve_zone(input: &str) -> Option<ZoneSpec> {
    let trimmed = input
        .trim()
        .trim_matches(|c: char| matches!(c, '.' | ',' | '?' | '!'));
    if trimmed.is_empty() {
        return None;
    }
    if let Some(place) = find_place(trimmed) {
        let tz: Tz = place.tz.parse().ok()?;
        return Some(ZoneSpec::Tz {
            tz,
            name: place.name.to_string(),
        });
    }
    if let Some(offset) = parse_utc_offset(trimmed) {
        let sign = if offset.local_minus_utc() < 0 {
            '-'
        } else {
            '+'
        };
        let mins = offset.local_minus_utc().abs() / 60;
        return Some(ZoneSpec::Fixed {
            offset,
            name: format!("UTC{}{:02}:{:02}", sign, mins / 60, mins % 60),
        });
    }
    if trimmed.contains('/') {
        if let Ok(tz) = trimmed.parse::<Tz>() {
            return Some(ZoneSpec::Tz {
                tz,
                name: tz.name().to_string(),
            });
        }
    }
    if let Some((tz, label)) = abbreviation_to_tz(trimmed) {
        return Some(ZoneSpec::Tz { tz, name: label });
    }
    None
}

#[derive(Debug, Clone)]
pub struct TimeAnswer {
    pub title: String,
    pub subtitle: String,
    pub copy_text: String,
    pub target_zone: String,
    pub target_abbr: String,
    pub target_offset_minutes: i32,
    pub target_hhmm: String,
    pub day_diff: i64,
    pub is_conversion: bool,
    pub date_text: String,
    pub utc_offset_text: String,
    pub local_time: String,
    pub source_zone: String,
    pub source_time: String,
}

fn local_zone_spec(local_tz: Tz) -> ZoneSpec {
    ZoneSpec::Tz {
        tz: local_tz,
        name: local_tz.name().to_string(),
    }
}

fn day_diff(target: NaiveDate, reference: NaiveDate) -> i64 {
    (target - reference).num_days()
}

fn diff_suffix(diff: i64) -> String {
    match diff {
        0 => String::new(),
        1 => " (+1 day)".into(),
        -1 => " (-1 day)".into(),
        n if n > 0 => format!(" (+{n} days)"),
        n => format!(" ({n} days)"),
    }
}

fn relative_to_local(target_date: NaiveDate, local_date: NaiveDate) -> String {
    match day_diff(target_date, local_date) {
        0 => "today".into(),
        1 => "tomorrow (+1 day)".into(),
        -1 => "yesterday (-1 day)".into(),
        n if n > 0 => format!("+{n} days"),
        n => format!("{n} days"),
    }
}

fn parse_time_token(token: &str) -> Option<(u32, u32)> {
    let lower = token.to_lowercase();
    if lower == "noon" {
        return Some((12, 0));
    }
    if lower == "midnight" {
        return Some((0, 0));
    }
    let (core, meridiem) = if let Some(rest) = lower.strip_suffix("am") {
        (rest, Some(false))
    } else if let Some(rest) = lower.strip_suffix("pm") {
        (rest, Some(true))
    } else {
        (lower.as_str(), None)
    };
    let (h_str, m_str) = match core.split_once(':') {
        Some((h, m)) => (h, Some(m)),
        None => (core, None),
    };
    if h_str.is_empty() || !h_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut hour: u32 = h_str.parse().ok()?;
    let minute: u32 = match m_str {
        Some(m) if !m.is_empty() && m.len() <= 2 && m.chars().all(|c| c.is_ascii_digit()) => {
            m.parse().ok()?
        }
        Some(_) => return None,
        None => 0,
    };
    if minute >= 60 {
        return None;
    }
    if let Some(pm) = meridiem {
        if hour == 0 || hour > 12 {
            return None;
        }
        if pm && hour != 12 {
            hour += 12;
        }
        if !pm && hour == 12 {
            hour = 0;
        }
    } else if hour > 23 {
        return None;
    }
    Some((hour, minute))
}

/// Parse a leading time (`10am`, `10:30 pm`, `noon`) and optional day word (`tomorrow`).
/// Returns `(time, tomorrow, rest)`.
fn parse_time_prefix(text: &str) -> Option<(NaiveTime, bool, String)> {
    let tokens: Vec<&str> = text.split_whitespace().collect();
    let mut index = 0usize;
    if tokens
        .get(index)
        .is_some_and(|t| t.eq_ignore_ascii_case("at"))
    {
        index += 1;
    }
    let mut tomorrow = false;
    if let Some(tok) = tokens.get(index) {
        match tok.to_lowercase().as_str() {
            "tomorrow" => {
                tomorrow = true;
                index += 1;
            }
            "today" | "tonight" => {
                index += 1;
            }
            _ => {}
        }
    }
    let first = *tokens.get(index)?;
    let (hour, minute) = if let Some(hm) = parse_time_token(first) {
        index += 1;
        // Separate am/pm token (`10 am`, `10:30 PM`).
        let first_has_meridiem =
            first.to_lowercase().ends_with("am") || first.to_lowercase().ends_with("pm");
        if !first_has_meridiem {
            if let Some(next) = tokens.get(index) {
                let next_lower = next.to_lowercase();
                if next_lower == "am" || next_lower == "pm" {
                    let combined = format!("{first}{next_lower}");
                    if let Some(parsed) = parse_time_token(&combined) {
                        index += 1;
                        parsed
                    } else {
                        hm
                    }
                } else {
                    hm
                }
            } else {
                hm
            }
        } else {
            hm
        }
    } else {
        return None;
    };
    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    let rest = tokens[index..].join(" ");
    Some((time, tomorrow, rest))
}

fn split_zone_parts(rest: &str) -> Option<(Option<String>, String)> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    if let Some(after) = lower.strip_prefix("in ") {
        let original = &trimmed[trimmed.len() - after.len()..];
        return Some((None, original.trim().to_string()));
    }
    // Split on the first standalone separator word (`in`, `to`, `as`, `→`).
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    for idx in 1..tokens.len() {
        let sep = tokens[idx].to_lowercase();
        let is_sep = matches!(sep.as_str(), "in" | "to" | "as" | "→");
        if is_sep {
            let left = tokens[..idx].join(" ");
            let right = tokens[idx + 1..].join(" ");
            if !right.is_empty() {
                return Some((Some(left), right));
            }
        }
    }
    // No separator: treat the remainder as the target zone, time interpreted in local zone.
    Some((None, trimmed.to_string()))
}

fn time_in_place(query: &str) -> Option<String> {
    let trimmed = query.trim().trim_end_matches('?').trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_lowercase();
    for prefix in [
        "what time is it in ",
        "what's the time in ",
        "what is the time in ",
        "whats the time in ",
        "current time in ",
        "local time in ",
        "the time in ",
        "time in ",
        "time at ",
        "time for ",
    ] {
        if lower.starts_with(prefix) && trimmed.len() > prefix.len() {
            let candidate = trimmed[prefix.len()..].trim();
            if !candidate.is_empty() && !candidate.contains(' ')
                || candidate.split_whitespace().count() <= 3
            {
                if !candidate.is_empty() {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    for suffix in [" local time", " current time", " time"] {
        if lower.ends_with(suffix) && trimmed.len() > suffix.len() {
            let candidate = trimmed[..trimmed.len() - suffix.len()].trim();
            if !candidate.is_empty() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

/// Compute a timezone answer for `query` at a fixed instant (tests and provider share this).
pub fn query_timezone_at(query: &str, now_utc: DateTime<Utc>, local_tz: Tz) -> Option<TimeAnswer> {
    let trimmed = query.trim().trim_end_matches('?').trim();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        return None;
    }
    let local = local_zone_spec(local_tz);

    // 1) "time in <place>" / "<place> local time"
    if let Some(place_text) = time_in_place(trimmed) {
        let target = resolve_zone(&place_text)?;
        let target_display = target.display(now_utc);
        let local_display = local.display(now_utc);
        let diff = day_diff(target_display.local.date(), local_display.local.date());
        let relative = relative_to_local(target_display.local.date(), local_display.local.date());
        let title = format!("{} in {}", target_display.hhmm(), target_display.name);
        let subtitle = format!(
            "{} · {} ({}) · {}",
            target_display.date_text(),
            target_display.abbr,
            target_display.utc_offset_text(),
            relative
        );
        let copy_text = format!(
            "{} {} ({}, {} {})",
            target_display.hhmm(),
            target_display.abbr,
            target_display.full_date_text(),
            target_display.zone_name,
            target_display.utc_offset_text()
        );
        return Some(TimeAnswer {
            title,
            subtitle,
            copy_text,
            target_zone: target_display.zone_name.clone(),
            target_abbr: target_display.abbr.clone(),
            target_offset_minutes: target_display.offset_minutes,
            target_hhmm: target_display.hhmm(),
            day_diff: diff,
            is_conversion: false,
            date_text: target_display.full_date_text(),
            utc_offset_text: target_display.utc_offset_text(),
            local_time: format!("{} {}", local_display.hhmm(), local_display.abbr),
            source_zone: String::new(),
            source_time: String::new(),
        });
    }

    // 2) "<time> <zone1> in/to <zone2>" or "<time> in <zone2>"
    let (time, tomorrow, rest) = parse_time_prefix(trimmed)?;
    let (source_text, target_text) = split_zone_parts(&rest)?;
    let source = match source_text {
        Some(text) => resolve_zone(&text)?,
        None => local.clone(),
    };
    let target = resolve_zone(&target_text)?;

    let local_date = now_utc.with_timezone(&local_tz).date_naive();
    let base_date = if tomorrow {
        local_date + Duration::days(1)
    } else {
        local_date
    };
    let source_naive = base_date.and_time(time);
    let instant = source.to_utc(source_naive)?;
    let source_display = source.display(instant);
    let target_display = target.display(instant);
    let local_display = local.display(now_utc);
    let diff = day_diff(target_display.local.date(), source_display.local.date());
    let suffix = diff_suffix(diff);
    let title = format!(
        "{} {} = {} {}{}",
        source_display.hhmm(),
        source_display.abbr,
        target_display.hhmm(),
        target_display.abbr,
        suffix
    );
    let subtitle = format!("{} · {}", target_display.date_text(), target_display.zone_name);
    let copy_text = format!(
        "{} {} ({})",
        target_display.hhmm(),
        target_display.abbr,
        target_display.full_date_text()
    );
    Some(TimeAnswer {
        title,
        subtitle,
        copy_text,
        target_zone: target_display.zone_name.clone(),
        target_abbr: target_display.abbr.clone(),
        target_offset_minutes: target_display.offset_minutes,
        target_hhmm: target_display.hhmm(),
        day_diff: diff,
        is_conversion: true,
        date_text: target_display.full_date_text(),
        utc_offset_text: target_display.utc_offset_text(),
        local_time: format!("{} {}", local_display.hhmm(), local_display.abbr),
        source_zone: source_display.zone_name.clone(),
        source_time: format!("{} {}", source_display.hhmm(), source_display.abbr),
    })
}

fn local_tz() -> Tz {
    let name = iana_time_zone::get_timezone().unwrap_or_else(|_| "UTC".into());
    name.parse::<Tz>().unwrap_or(Tz::UTC)
}

fn copy_action(text: &str, title: &str, primary: bool) -> ResultAction {
    let action_id = format!("sp.copy:{}", encode_payload(text));
    ResultAction {
        id: action_id.clone(),
        title: title.to_string(),
        kind: ActionKind::CopyText {
            text: text.to_string(),
        },
        shortcut: if primary { Some("Enter".into()) } else { None },
        is_primary: primary,
    }
}

fn item_for(query: &str, answer: &TimeAnswer) -> ResultItem {
    let id = format!("tz:{}", encode_payload(&answer.copy_text));
    let settings_url = "ms-settings:dateandtime";
    let open_action_id = format!("sp.open-url:{}", encode_payload(settings_url));
    let mut item = ResultItem::new(
        id,
        answer.title.clone(),
        ResultCategory::Calculation,
        IconRef::Symbol {
            name: "clock".into(),
        },
        0.90,
        PROVIDER_ID,
    )
    .with_subtitle(answer.subtitle.clone())
    .with_action(copy_action(&answer.copy_text, "Copy Time", true))
    .with_action(ResultAction {
        id: open_action_id.clone(),
        title: "Date & Time Settings".into(),
        kind: ActionKind::OpenUrl {
            url: settings_url.to_string(),
        },
        shortcut: None,
        is_primary: false,
    })
    .with_metadata("kind", "time")
    .with_metadata("timezone", answer.target_zone.clone())
    .with_metadata("abbreviation", answer.target_abbr.clone())
    .with_metadata("utcOffsetMinutes", answer.target_offset_minutes.to_string())
    .with_metadata("utcOffset", answer.utc_offset_text.clone())
    .with_metadata("date", answer.date_text.clone())
    .with_metadata("localTime", answer.local_time.clone())
    .with_metadata("dayDiff", answer.day_diff.to_string())
    .with_metadata("copy", answer.copy_text.clone())
    .with_metadata("expression", query.trim().to_string());
    if !answer.source_zone.is_empty() {
        item = item
            .with_metadata("sourceZone", answer.source_zone.clone())
            .with_metadata("sourceTime", answer.source_time.clone());
    }
    item.badge = Some("Time".into());
    item.preview = PreviewData::Calculation {
        expression: query.trim().to_string(),
        result: answer.title.clone(),
    };
    item
}

pub struct TimezoneProvider;

impl Default for TimezoneProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl TimezoneProvider {
    pub fn new() -> Self {
        Self
    }
}

impl ResultProvider for TimezoneProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Time Zones"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::Calculation]
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() {
            return Vec::new();
        }
        // Cheap pre-filter to avoid parsing arithmetic every time.
        let lower = raw.to_lowercase();
        let looks_time = lower.contains("time")
            || lower.contains("am")
            || lower.contains("pm")
            || lower.contains(':')
            || lower.chars().any(|c| c.is_ascii_digit());
        if !looks_time {
            return Vec::new();
        }
        let answer = query_timezone_at(raw, Utc::now(), local_tz());
        match answer {
            Some(answer) => vec![item_for(raw, &answer)],
            None => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn at(text: &str) -> TimeAnswer {
        // 2026-12-22 12:00:00 UTC (Tuesday); Jerusalem (local) is UTC+2 in December.
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap();
        let local: Tz = "Asia/Jerusalem".parse().unwrap();
        query_timezone_at(text, now, local)
            .unwrap_or_else(|| panic!("no timezone answer for {text:?}"))
    }

    fn at_opt(text: &str) -> Option<TimeAnswer> {
        let now = Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap();
        let local: Tz = "Asia/Jerusalem".parse().unwrap();
        query_timezone_at(text, now, local)
    }

    #[test]
    fn time_in_major_cities() {
        let a = at("time in Tokyo");
        assert_eq!(a.title, "21:00 in Tokyo");
        assert_eq!(a.target_abbr, "JST");
        assert_eq!(a.target_offset_minutes, 540);
        assert_eq!(a.day_diff, 0);
        assert!(a.subtitle.contains("JST (UTC+09:00)"));
        assert_eq!(a.date_text, "Tuesday 22 Dec 2026");
        assert_eq!(a.utc_offset_text, "UTC+09:00");
        assert_eq!(a.local_time, "14:00 IST");
        assert!(a.source_zone.is_empty());

        let a = at("what time is it in New York");
        assert_eq!(a.target_abbr, "EST");
        assert_eq!(a.title, "07:00 in New York");

        let a = at("Japan local time");
        assert_eq!(a.title, "21:00 in Tokyo");

        let a = at("London time");
        assert_eq!(a.target_abbr, "GMT");
        assert_eq!(a.title, "12:00 in London");
    }

    #[test]
    fn conversions_across_time_zones() {
        let a = at("10am PST in Tokyo");
        assert_eq!(a.title, "10:00 PST = 03:00 JST (+1 day)");
        assert_eq!(a.target_abbr, "JST");
        assert_eq!(a.day_diff, 1);
        assert!(a.is_conversion);
        assert_eq!(a.subtitle, "Wednesday 23 Dec · Asia/Tokyo");
        assert_eq!(a.source_zone, "America/Los_Angeles");
        assert_eq!(a.source_time, "10:00 PST");
        assert_eq!(a.date_text, "Wednesday 23 Dec 2026");
        assert_eq!(a.local_time, "14:00 IST");

        let a = at("3pm London in Tokyo");
        assert_eq!(a.title, "15:00 GMT = 00:00 JST (+1 day)");
        assert_eq!(a.day_diff, 1);

        let a = at("10:30 AM EST to Berlin");
        assert_eq!(a.title, "10:30 EST = 16:30 CET");
        assert_eq!(a.target_abbr, "CET");

        let a = at("10am in Tokyo");
        // Local time is Jerusalem (UTC+2): 10:00 IST → 17:00 JST.
        assert_eq!(a.title, "10:00 IST = 17:00 JST");
    }

    #[test]
    fn dst_is_applied_for_city_zones() {
        let summer = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        let local: Tz = "Asia/Jerusalem".parse().unwrap();
        let a = query_timezone_at("time in New York", summer, local).unwrap();
        assert_eq!(a.target_abbr, "EDT");
        assert_eq!(a.title, "08:00 in New York");
        let a = query_timezone_at("12pm New York in London", summer, local).unwrap();
        assert_eq!(a.title, "12:00 EDT = 17:00 BST");
        assert_eq!(a.target_abbr, "BST");
    }

    #[test]
    fn abbreviations_and_disambiguation() {
        let a = at("10am UTC in Tokyo");
        assert_eq!(a.title, "10:00 UTC = 19:00 JST");
        let a = at("10am GMT in Paris");
        assert_eq!(a.title, "10:00 UTC = 11:00 CET");
        assert!(resolve_zone("UTC+2").is_some());
        assert!(resolve_zone("IST").is_some());
        assert!(resolve_zone("Asia/Tokyo").is_some());
        assert!(resolve_zone("Atlantis").is_none());
    }

    #[test]
    fn non_timezone_queries_do_not_match() {
        assert!(at_opt("2+2").is_none());
        assert!(at_opt("Tokyo").is_none());
        assert!(at_opt("Display").is_none());
        assert!(at_opt("time in Atlantis").is_none());
        assert!(at_opt("10am Mars in Tokyo").is_none());
        assert!(at_opt("time in").is_none());
    }

    #[test]
    fn provider_emits_item_with_preview_and_actions() {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse("time in Tokyo");
        let query = SearchQuery {
            raw: parsed.raw,
            text: parsed.text,
            terms: parsed.terms,
            phrases: parsed.phrases,
            filters: parsed.filters,
            exclusions: parsed.exclusions,
            expr: parsed.expr,
            limit: 12,
        };
        let items = TimezoneProvider::new().query(&ctx, &query);
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.provider, "timezone");
        assert_eq!(item.category, ResultCategory::Calculation);
        assert_eq!(
            item.metadata.get("timezone").map(String::as_str),
            Some("Asia/Tokyo")
        );
        assert!(item.title.ends_with("in Tokyo"));
        assert_eq!(item.actions[0].title, "Copy Time");
        assert!(item.actions[0].is_primary);
        assert_eq!(
            item.metadata.get("utcOffset").map(String::as_str),
            Some("UTC+09:00")
        );
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "time in Tokyo");
                assert_eq!(result, &item.title);
                assert!(result.ends_with("in Tokyo"));
                assert!(!result.contains('\n'));
            }
            other => panic!("unexpected preview {other:?}"),
        }
    }

    #[test]
    fn conversion_item_is_single_line_equation() {
        let a = at("10am PST in Tokyo");
        let item = item_for("10am PST in Tokyo", &a);
        assert_eq!(item.title, "10:00 PST = 03:00 JST (+1 day)");
        assert_eq!(item.subtitle.as_deref(), Some("Wednesday 23 Dec · Asia/Tokyo"));
        assert_eq!(
            item.metadata.get("sourceZone").map(String::as_str),
            Some("America/Los_Angeles")
        );
        assert_eq!(
            item.metadata.get("sourceTime").map(String::as_str),
            Some("10:00 PST")
        );
        assert_eq!(
            item.metadata.get("date").map(String::as_str),
            Some("Wednesday 23 Dec 2026")
        );
        assert_eq!(
            item.metadata.get("localTime").map(String::as_str),
            Some("14:00 IST")
        );
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "10am PST in Tokyo");
                assert_eq!(result, "10:00 PST = 03:00 JST (+1 day)");
                assert!(!result.contains('\n'));
            }
            other => panic!("unexpected preview {other:?}"),
        }
    }
}
