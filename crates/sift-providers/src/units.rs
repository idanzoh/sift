//! Natural-language unit & measurement conversions
//! (`10 km in miles`, `5 ft 11 in in cm`, `100 F to C`, `2 hours to minutes`, `1 GB to MB`).

use sift_core::model::{
    ActionKind, IconRef, PreviewData, ResultAction, ResultCategory, ResultItem,
};
use sift_core::provider::{ProviderContext, ResultProvider};
use sift_core::SearchQuery;

use crate::util::{encode_payload, format_number, format_sig, parse_number};

pub const PROVIDER_ID: &str = "units";

type DimSig = [i8; 7];

const LENGTH: DimSig = [1, 0, 0, 0, 0, 0, 0];
const MASS: DimSig = [0, 1, 0, 0, 0, 0, 0];
const TIME: DimSig = [0, 0, 1, 0, 0, 0, 0];
const TEMP: DimSig = [0, 0, 0, 1, 0, 0, 0];
const CURRENT: DimSig = [0, 0, 0, 0, 1, 0, 0];
const DATA: DimSig = [0, 0, 0, 0, 0, 1, 0];
const ANGLE: DimSig = [0, 0, 0, 0, 0, 0, 1];
const AREA: DimSig = [2, 0, 0, 0, 0, 0, 0];
const VOLUME: DimSig = [3, 0, 0, 0, 0, 0, 0];
const SPEED: DimSig = [1, 0, -1, 0, 0, 0, 0];
const FORCE: DimSig = [1, 1, -2, 0, 0, 0, 0];
const ENERGY: DimSig = [2, 1, -2, 0, 0, 0, 0];
const POWER: DimSig = [2, 1, -3, 0, 0, 0, 0];
const PRESSURE: DimSig = [-1, 1, -2, 0, 0, 0, 0];
const FREQUENCY: DimSig = [0, 0, -1, 0, 0, 0, 0];
const DATA_RATE: DimSig = [0, 0, -1, 0, 0, 1, 0];
const VOLTAGE: DimSig = [2, 1, -3, 0, -1, 0, 0];
const RESISTANCE: DimSig = [2, 1, -3, 0, -2, 0, 0];
const CAPACITANCE: DimSig = [-2, -1, 4, 0, 2, 0, 0];

struct UnitDef {
    id: &'static str,
    symbol: &'static str,
    sig: DimSig,
    factor: f64,
    offset: f64,
    aliases: &'static [&'static str],
    prefixable: bool,
    affine: bool,
}

macro_rules! u {
    ($id:expr, $symbol:expr, $sig:expr, $factor:expr, $prefixable:expr, [$($alias:expr),* $(,)?]) => {
        UnitDef {
            id: $id,
            symbol: $symbol,
            sig: $sig,
            factor: $factor,
            offset: 0.0,
            aliases: &[$($alias),*],
            prefixable: $prefixable,
            affine: false,
        }
    };
}

macro_rules! temp_unit {
    ($id:expr, $symbol:expr, $factor:expr, $offset:expr, [$($alias:expr),* $(,)?]) => {
        UnitDef {
            id: $id,
            symbol: $symbol,
            sig: TEMP,
            factor: $factor,
            offset: $offset,
            aliases: &[$($alias),*],
            prefixable: false,
            affine: true,
        }
    };
}

static UNITS: &[UnitDef] = &[
    // Length (base meter)
    u!(
        "meter",
        "m",
        LENGTH,
        1.0,
        true,
        ["m", "meter", "meters", "metre", "metres"]
    ),
    u!(
        "kilometer",
        "km",
        LENGTH,
        1000.0,
        false,
        ["km", "kilometer", "kilometers", "kilometre", "kilometres"]
    ),
    u!(
        "centimeter",
        "cm",
        LENGTH,
        0.01,
        false,
        [
            "cm",
            "centimeter",
            "centimeters",
            "centimetre",
            "centimetres"
        ]
    ),
    u!(
        "millimeter",
        "mm",
        LENGTH,
        0.001,
        false,
        [
            "mm",
            "millimeter",
            "millimeters",
            "millimetre",
            "millimetres"
        ]
    ),
    u!(
        "micrometer",
        "µm",
        LENGTH,
        1e-6,
        false,
        [
            "µm",
            "μm",
            "um",
            "micrometer",
            "micrometers",
            "micron",
            "microns"
        ]
    ),
    u!(
        "nanometer",
        "nm",
        LENGTH,
        1e-9,
        false,
        ["nm", "nanometer", "nanometers", "nanometre", "nanometres"]
    ),
    u!(
        "mile",
        "mi",
        LENGTH,
        1609.344,
        false,
        ["mi", "mile", "miles"]
    ),
    u!("yard", "yd", LENGTH, 0.9144, false, ["yd", "yard", "yards"]),
    u!("foot", "ft", LENGTH, 0.3048, false, ["ft", "foot", "feet"]),
    u!(
        "inch",
        "in",
        LENGTH,
        0.0254,
        false,
        ["in", "inch", "inches", "\""]
    ),
    u!(
        "nauticalmile",
        "nmi",
        LENGTH,
        1852.0,
        false,
        [
            "nmi",
            "nauticalmile",
            "nauticalmile",
            "nautical mile",
            "nautical miles"
        ]
    ),
    u!(
        "astronomicalunit",
        "AU",
        LENGTH,
        149_597_870_700.0,
        false,
        ["au", "astronomical unit", "astronomical units"]
    ),
    u!(
        "lightyear",
        "ly",
        LENGTH,
        9.4607304725808e15,
        false,
        ["ly", "lightyear", "light year", "light years"]
    ),
    u!(
        "parsec",
        "pc",
        LENGTH,
        3.0856775814913673e16,
        false,
        ["pc", "parsec", "parsecs"]
    ),
    u!(
        "angstrom",
        "Å",
        LENGTH,
        1e-10,
        false,
        ["angstrom", "angstroms", "Å"]
    ),
    u!(
        "furlong",
        "furlong",
        LENGTH,
        201.168,
        false,
        ["furlong", "furlongs"]
    ),
    // Mass (base kilogram)
    u!(
        "kilogram",
        "kg",
        MASS,
        1.0,
        false,
        ["kg", "kilogram", "kilograms", "kilo", "kilos"]
    ),
    u!(
        "gram",
        "g",
        MASS,
        0.001,
        true,
        ["g", "gram", "grams", "gramme", "grammes"]
    ),
    u!(
        "tonne",
        "t",
        MASS,
        1000.0,
        false,
        ["t", "tonne", "tonnes", "metric ton", "metric tons"]
    ),
    u!(
        "pound",
        "lb",
        MASS,
        0.45359237,
        false,
        ["lb", "lbs", "pound", "pounds"]
    ),
    u!(
        "ounce",
        "oz",
        MASS,
        0.028349523125,
        false,
        ["oz", "ounce", "ounces"]
    ),
    u!(
        "stone",
        "st",
        MASS,
        6.35029318,
        false,
        ["st", "stone", "stones"]
    ),
    u!(
        "shortton",
        "ton",
        MASS,
        907.18474,
        false,
        ["ton", "tons", "short ton", "short tons"]
    ),
    u!(
        "longton",
        "long ton",
        MASS,
        1016.0469088,
        false,
        ["longton", "long ton", "long tons"]
    ),
    u!(
        "carat",
        "ct",
        MASS,
        0.0002,
        false,
        ["ct", "carat", "carats"]
    ),
    u!(
        "grain",
        "gr",
        MASS,
        0.00006479891,
        false,
        ["gr", "grain", "grains"]
    ),
    // Temperature (base kelvin, affine)
    temp_unit!(
        "celsius",
        "°C",
        1.0,
        273.15,
        [
            "C",
            "°C",
            "℃",
            "celsius",
            "centigrade",
            "degree celsius",
            "degrees celsius"
        ]
    ),
    temp_unit!(
        "fahrenheit",
        "°F",
        5.0 / 9.0,
        273.15 - 32.0 * 5.0 / 9.0,
        [
            "F",
            "°F",
            "℉",
            "fahrenheit",
            "degree fahrenheit",
            "degrees fahrenheit"
        ]
    ),
    temp_unit!(
        "kelvin",
        "K",
        1.0,
        0.0,
        ["K", "kelvin", "kelvins", "degree kelvin", "degrees kelvin"]
    ),
    temp_unit!(
        "rankine",
        "°R",
        5.0 / 9.0,
        0.0,
        ["R", "°R", "rankine", "degree rankine", "degrees rankine"]
    ),
    // Volume (base cubic meter)
    u!(
        "liter",
        "L",
        VOLUME,
        0.001,
        true,
        ["l", "L", "liter", "liters", "litre", "litres"]
    ),
    u!(
        "milliliter",
        "mL",
        VOLUME,
        1e-6,
        false,
        [
            "ml",
            "mL",
            "milliliter",
            "milliliters",
            "millilitre",
            "millilitres"
        ]
    ),
    u!(
        "cubicmeter",
        "m³",
        VOLUME,
        1.0,
        false,
        [
            "m3",
            "m³",
            "cubicmeter",
            "cubic meter",
            "cubic meters",
            "cubic metre",
            "cubic metres"
        ]
    ),
    u!(
        "cubiccentimeter",
        "cm³",
        VOLUME,
        1e-6,
        false,
        [
            "cm3",
            "cm³",
            "cc",
            "cubic centimeter",
            "cubic centimeters",
            "cubic centimetre",
            "cubic centimetres"
        ]
    ),
    u!(
        "gallon",
        "gal",
        VOLUME,
        0.003785411784,
        false,
        ["gal", "gallon", "gallons", "us gallon", "us gallons"]
    ),
    u!(
        "ukgallon",
        "UK gal",
        VOLUME,
        0.00454609,
        false,
        [
            "ukgal",
            "imperial gallon",
            "imperial gallons",
            "uk gallon",
            "uk gallons"
        ]
    ),
    u!(
        "quart",
        "qt",
        VOLUME,
        0.000946352946,
        false,
        ["qt", "quart", "quarts"]
    ),
    u!(
        "pint",
        "pt",
        VOLUME,
        0.000473176473,
        false,
        ["pt", "pint", "pints"]
    ),
    u!(
        "cup",
        "cup",
        VOLUME,
        0.0002365882365,
        false,
        ["cup", "cups"]
    ),
    u!(
        "floz",
        "fl oz",
        VOLUME,
        0.0000295735295625,
        false,
        ["floz", "fl oz", "fluid ounce", "fluid ounces"]
    ),
    u!(
        "tablespoon",
        "tbsp",
        VOLUME,
        0.00001478676478125,
        false,
        ["tbsp", "tablespoon", "tablespoons"]
    ),
    u!(
        "teaspoon",
        "tsp",
        VOLUME,
        0.00000492892159375,
        false,
        ["tsp", "teaspoon", "teaspoons"]
    ),
    u!(
        "barrel",
        "bbl",
        VOLUME,
        0.158987294928,
        false,
        ["bbl", "barrel", "barrels"]
    ),
    u!(
        "cubicinch",
        "in³",
        VOLUME,
        0.000016387064,
        false,
        ["in3", "in³", "cubic inch", "cubic inches"]
    ),
    u!(
        "cubicfoot",
        "ft³",
        VOLUME,
        0.028316846592,
        false,
        ["ft3", "ft³", "cubic foot", "cubic feet"]
    ),
    u!(
        "cubicyard",
        "yd³",
        VOLUME,
        0.764554857984,
        false,
        ["yd3", "yd³", "cubic yard", "cubic yards"]
    ),
    // Area (base square meter)
    u!(
        "sqmeter",
        "m²",
        AREA,
        1.0,
        false,
        [
            "m2",
            "m²",
            "sqm",
            "sq m",
            "square meter",
            "square meters",
            "square metre",
            "square metres"
        ]
    ),
    u!(
        "sqkilometer",
        "km²",
        AREA,
        1e6,
        false,
        [
            "km2",
            "km²",
            "sq km",
            "square kilometer",
            "square kilometers",
            "square kilometre",
            "square kilometres"
        ]
    ),
    u!(
        "sqcentimeter",
        "cm²",
        AREA,
        1e-4,
        false,
        [
            "cm2",
            "cm²",
            "sq cm",
            "square centimeter",
            "square centimeters"
        ]
    ),
    u!(
        "sqmillimeter",
        "mm²",
        AREA,
        1e-6,
        false,
        ["mm2", "mm²", "sq mm"]
    ),
    u!(
        "hectare",
        "ha",
        AREA,
        10000.0,
        false,
        ["ha", "hectare", "hectares"]
    ),
    u!("acre", "ac", AREA, 4046.8564224, false, ["acre", "acres"]),
    u!(
        "sqfoot",
        "ft²",
        AREA,
        0.09290304,
        false,
        ["ft2", "ft²", "sqft", "sq ft", "square foot", "square feet"]
    ),
    u!(
        "sqinch",
        "in²",
        AREA,
        0.00064516,
        false,
        [
            "in2",
            "in²",
            "sqin",
            "sq in",
            "square inch",
            "square inches"
        ]
    ),
    u!(
        "sqyard",
        "yd²",
        AREA,
        0.83612736,
        false,
        ["yd2", "yd²", "sqyd", "sq yd", "square yard", "square yards"]
    ),
    u!(
        "sqmile",
        "mi²",
        AREA,
        2_589_988.110336,
        false,
        ["mi2", "mi²", "sqmi", "sq mi", "square mile", "square miles"]
    ),
    // Speed (base meter/second)
    u!(
        "mps",
        "m/s",
        SPEED,
        1.0,
        false,
        [
            "m/s",
            "mps",
            "meter per second",
            "meters per second",
            "metre per second",
            "metres per second"
        ]
    ),
    u!(
        "kmh",
        "km/h",
        SPEED,
        1.0 / 3.6,
        false,
        [
            "km/h",
            "kph",
            "kmh",
            "km/hr",
            "kilometer per hour",
            "kilometers per hour",
            "kilometre per hour",
            "kilometres per hour"
        ]
    ),
    u!(
        "mph",
        "mph",
        SPEED,
        0.44704,
        false,
        ["mph", "mi/h", "mile per hour", "miles per hour"]
    ),
    u!(
        "knot",
        "kn",
        SPEED,
        0.5144444444444444,
        false,
        ["kn", "kt", "knot", "knots"]
    ),
    u!(
        "fps",
        "ft/s",
        SPEED,
        0.3048,
        false,
        ["ft/s", "fps", "foot per second", "feet per second"]
    ),
    // Time (base second)
    u!(
        "second",
        "s",
        TIME,
        1.0,
        true,
        ["s", "sec", "secs", "second", "seconds"]
    ),
    u!(
        "nanosecond",
        "ns",
        TIME,
        1e-9,
        false,
        ["ns", "nanosecond", "nanoseconds"]
    ),
    u!(
        "microsecond",
        "µs",
        TIME,
        1e-6,
        false,
        ["µs", "μs", "us", "microsecond", "microseconds"]
    ),
    u!(
        "millisecond",
        "ms",
        TIME,
        0.001,
        false,
        ["ms", "millisecond", "milliseconds"]
    ),
    u!(
        "minute",
        "min",
        TIME,
        60.0,
        false,
        ["min", "mins", "minute", "minutes"]
    ),
    u!(
        "hour",
        "h",
        TIME,
        3600.0,
        false,
        ["h", "hr", "hrs", "hour", "hours"]
    ),
    u!("day", "d", TIME, 86400.0, false, ["d", "day", "days"]),
    u!("week", "wk", TIME, 604800.0, false, ["wk", "week", "weeks"]),
    u!(
        "month",
        "mo",
        TIME,
        2_629_800.0,
        false,
        ["mo", "month", "months"]
    ),
    u!(
        "year",
        "yr",
        TIME,
        31_557_600.0,
        false,
        ["yr", "year", "years"]
    ),
    u!(
        "decade",
        "decade",
        TIME,
        315_576_000.0,
        false,
        ["decade", "decades"]
    ),
    u!(
        "century",
        "century",
        TIME,
        3_155_760_000.0,
        false,
        ["century", "centuries"]
    ),
    u!(
        "fortnight",
        "fortnight",
        TIME,
        1_209_600.0,
        false,
        ["fortnight", "fortnights"]
    ),
    // Digital storage (base byte; bit listed before byte so lowercase `b` resolves to bit)
    u!("bit", "bit", DATA, 0.125, false, ["bit", "bits", "b"]),
    u!("byte", "B", DATA, 1.0, true, ["B", "byte", "bytes"]),
    u!(
        "kilobyte",
        "KB",
        DATA,
        1000.0,
        false,
        ["kB", "KB", "kb", "kilobyte", "kilobytes"]
    ),
    u!(
        "megabyte",
        "MB",
        DATA,
        1e6,
        false,
        ["MB", "mb", "megabyte", "megabytes"]
    ),
    u!(
        "gigabyte",
        "GB",
        DATA,
        1e9,
        false,
        ["GB", "gb", "gigabyte", "gigabytes"]
    ),
    u!(
        "terabyte",
        "TB",
        DATA,
        1e12,
        false,
        ["TB", "tb", "terabyte", "terabytes"]
    ),
    u!(
        "petabyte",
        "PB",
        DATA,
        1e15,
        false,
        ["PB", "pb", "petabyte", "petabytes"]
    ),
    u!(
        "kibibyte",
        "KiB",
        DATA,
        1024.0,
        false,
        ["KiB", "kib", "kibibyte", "kibibytes"]
    ),
    u!(
        "mebibyte",
        "MiB",
        DATA,
        1_048_576.0,
        false,
        ["MiB", "mib", "mebibyte", "mebibytes"]
    ),
    u!(
        "gibibyte",
        "GiB",
        DATA,
        1_073_741_824.0,
        false,
        ["GiB", "gib", "gibibyte", "gibibytes"]
    ),
    u!(
        "tebibyte",
        "TiB",
        DATA,
        1_099_511_627_776.0,
        false,
        ["TiB", "tib", "tebibyte", "tebibytes"]
    ),
    u!(
        "pebibyte",
        "PiB",
        DATA,
        1_125_899_906_842_624.0,
        false,
        ["PiB", "pib", "pebibyte", "pebibytes"]
    ),
    u!(
        "kilobit",
        "Kbit",
        DATA,
        125.0,
        false,
        ["Kbit", "Kb", "kilobit", "kilobits"]
    ),
    u!(
        "megabit",
        "Mbit",
        DATA,
        125_000.0,
        false,
        ["Mbit", "Mb", "megabit", "megabits"]
    ),
    u!(
        "gigabit",
        "Gbit",
        DATA,
        125_000_000.0,
        false,
        ["Gbit", "Gb", "gigabit", "gigabits"]
    ),
    u!(
        "terabit",
        "Tbit",
        DATA,
        1.25e11,
        false,
        ["Tbit", "Tb", "terabit", "terabits"]
    ),
    // Data rates (base byte/second)
    u!(
        "bps",
        "bps",
        DATA_RATE,
        0.125,
        false,
        [
            "bps",
            "bit/s",
            "bits/s",
            "bit per second",
            "bits per second"
        ]
    ),
    u!(
        "kbps",
        "kbps",
        DATA_RATE,
        125.0,
        false,
        ["kbps", "Kbps", "kilobit per second", "kilobits per second"]
    ),
    u!(
        "mbps",
        "Mbps",
        DATA_RATE,
        125_000.0,
        false,
        ["Mbps", "megabit per second", "megabits per second"]
    ),
    u!(
        "gbps",
        "Gbps",
        DATA_RATE,
        125_000_000.0,
        false,
        ["Gbps", "gigabit per second", "gigabits per second"]
    ),
    u!(
        "bytepersecond",
        "B/s",
        DATA_RATE,
        1.0,
        false,
        [
            "B/s",
            "byte/s",
            "bytes/s",
            "byte per second",
            "bytes per second"
        ]
    ),
    u!(
        "kbpersec",
        "KB/s",
        DATA_RATE,
        1000.0,
        false,
        [
            "KB/s",
            "kB/s",
            "kilobyte per second",
            "kilobytes per second"
        ]
    ),
    u!(
        "mbpersec",
        "MB/s",
        DATA_RATE,
        1e6,
        false,
        ["MB/s", "megabyte per second", "megabytes per second"]
    ),
    u!(
        "gbpersec",
        "GB/s",
        DATA_RATE,
        1e9,
        false,
        ["GB/s", "gigabyte per second", "gigabytes per second"]
    ),
    u!(
        "kibpersec",
        "KiB/s",
        DATA_RATE,
        1024.0,
        false,
        ["KiB/s", "kibibyte per second"]
    ),
    u!(
        "mibpersec",
        "MiB/s",
        DATA_RATE,
        1_048_576.0,
        false,
        ["MiB/s", "mebibyte per second"]
    ),
    u!(
        "gibpersec",
        "GiB/s",
        DATA_RATE,
        1_073_741_824.0,
        false,
        ["GiB/s", "gibibyte per second"]
    ),
    // Angle (base radian)
    u!(
        "degree",
        "deg",
        ANGLE,
        std::f64::consts::PI / 180.0,
        false,
        ["deg", "degree", "degrees", "°"]
    ),
    u!(
        "radian",
        "rad",
        ANGLE,
        1.0,
        false,
        ["rad", "radian", "radians"]
    ),
    u!(
        "gradian",
        "grad",
        ANGLE,
        std::f64::consts::PI / 200.0,
        false,
        ["grad", "gradian", "gradians", "gon"]
    ),
    u!(
        "arcminute",
        "arcmin",
        ANGLE,
        std::f64::consts::PI / 10800.0,
        false,
        ["arcmin", "arcminute", "arcminutes"]
    ),
    u!(
        "arcsecond",
        "arcsec",
        ANGLE,
        std::f64::consts::PI / 648000.0,
        false,
        ["arcsec", "arcsecond", "arcseconds"]
    ),
    u!(
        "turn",
        "turn",
        ANGLE,
        std::f64::consts::TAU,
        false,
        ["turn", "turns", "revolution", "revolutions"]
    ),
    // Pressure (base pascal)
    u!(
        "pascal",
        "Pa",
        PRESSURE,
        1.0,
        true,
        ["Pa", "pascal", "pascals"]
    ),
    u!("bar", "bar", PRESSURE, 100_000.0, true, ["bar", "bars"]),
    u!(
        "mbar",
        "mbar",
        PRESSURE,
        100.0,
        false,
        ["mbar", "millibar", "millibars"]
    ),
    u!(
        "atm",
        "atm",
        PRESSURE,
        101_325.0,
        false,
        ["atm", "atmosphere", "atmospheres"]
    ),
    u!("psi", "psi", PRESSURE, 6894.757293168, false, ["psi"]),
    u!(
        "torr",
        "mmHg",
        PRESSURE,
        133.322387415,
        false,
        ["torr", "mmHg"]
    ),
    u!("inhg", "inHg", PRESSURE, 3386.389, false, ["inHg"]),
    // Energy (base joule)
    u!("joule", "J", ENERGY, 1.0, true, ["J", "joule", "joules"]),
    u!(
        "calorie",
        "cal",
        ENERGY,
        4.184,
        false,
        ["cal", "calorie", "calories"]
    ),
    u!(
        "kilocalorie",
        "kcal",
        ENERGY,
        4184.0,
        false,
        [
            "kcal",
            "Cal",
            "Calorie",
            "Calories",
            "kilocalorie",
            "kilocalories"
        ]
    ),
    u!(
        "watthour",
        "Wh",
        ENERGY,
        3600.0,
        true,
        ["Wh", "watt hour", "watt hours", "watthour"]
    ),
    u!(
        "kilowatthour",
        "kWh",
        ENERGY,
        3.6e6,
        false,
        ["kWh", "kilowatt hour", "kilowatt hours", "kilowatthour"]
    ),
    u!(
        "electronvolt",
        "eV",
        ENERGY,
        1.602176634e-19,
        true,
        ["eV", "electronvolt", "electronvolts"]
    ),
    u!(
        "btu",
        "BTU",
        ENERGY,
        1055.05585262,
        false,
        [
            "BTU",
            "Btu",
            "btu",
            "british thermal unit",
            "british thermal units"
        ]
    ),
    u!("erg", "erg", ENERGY, 1e-7, false, ["erg", "ergs"]),
    // Power (base watt)
    u!("watt", "W", POWER, 1.0, true, ["W", "watt", "watts"]),
    u!(
        "horsepower",
        "hp",
        POWER,
        745.6998715822702,
        false,
        ["hp", "horsepower"]
    ),
    u!(
        "metric_horsepower",
        "PS",
        POWER,
        735.49875,
        false,
        ["PS", "metric horsepower"]
    ),
    // Frequency (base hertz)
    u!("hertz", "Hz", FREQUENCY, 1.0, true, ["Hz", "hertz"]),
    u!(
        "rpm",
        "rpm",
        FREQUENCY,
        1.0 / 60.0,
        false,
        ["rpm", "revolutions per minute"]
    ),
    // Force (base newton)
    u!("newton", "N", FORCE, 1.0, true, ["N", "newton", "newtons"]),
    u!(
        "lbf",
        "lbf",
        FORCE,
        4.4482216152605,
        false,
        ["lbf", "pound-force", "pound force", "pounds force"]
    ),
    u!(
        "kgf",
        "kgf",
        FORCE,
        9.80665,
        false,
        ["kgf", "kilogram-force", "kilogram force"]
    ),
    u!("dyne", "dyn", FORCE, 1e-5, false, ["dyn", "dyne", "dynes"]),
    // Electricity
    u!(
        "ampere",
        "A",
        CURRENT,
        1.0,
        true,
        ["A", "amp", "amps", "ampere", "amperes"]
    ),
    u!("volt", "V", VOLTAGE, 1.0, true, ["V", "volt", "volts"]),
    u!("ohm", "Ω", RESISTANCE, 1.0, true, ["Ω", "ohm", "ohms"]),
    u!("farad", "F", CAPACITANCE, 1.0, false, ["farad", "farads"]),
    u!(
        "microfarad",
        "µF",
        CAPACITANCE,
        1e-6,
        false,
        ["µF", "μF", "uF", "microfarad", "microfarads"]
    ),
    u!(
        "nanofarad",
        "nF",
        CAPACITANCE,
        1e-9,
        false,
        ["nF", "nanofarad", "nanofarads"]
    ),
    u!(
        "picofarad",
        "pF",
        CAPACITANCE,
        1e-12,
        false,
        ["pF", "picofarad", "picofarads"]
    ),
];

const PREFIXES: &[(&str, f64)] = &[
    ("da", 1e1),
    ("Y", 1e24),
    ("Z", 1e21),
    ("E", 1e18),
    ("P", 1e15),
    ("T", 1e12),
    ("G", 1e9),
    ("M", 1e6),
    ("k", 1e3),
    ("h", 1e2),
    ("d", 1e-1),
    ("c", 1e-2),
    ("m", 1e-3),
    ("u", 1e-6),
    ("µ", 1e-6),
    ("μ", 1e-6),
    ("n", 1e-9),
    ("p", 1e-12),
    ("f", 1e-15),
    ("a", 1e-18),
    ("z", 1e-21),
    ("y", 1e-24),
];

#[derive(Clone)]
struct ResolvedUnit {
    id: &'static str,
    symbol: String,
    sig: DimSig,
    factor: f64,
    offset: f64,
    affine: bool,
}

fn find_exact(token: &str) -> Option<&'static UnitDef> {
    for unit in UNITS {
        if unit.aliases.iter().any(|a| *a == token) {
            return Some(unit);
        }
    }
    None
}

fn find_ci(token: &str) -> Option<&'static UnitDef> {
    let lower = token.to_lowercase();
    for unit in UNITS {
        if unit.aliases.iter().any(|a| a.to_lowercase() == lower) {
            return Some(unit);
        }
    }
    None
}

fn lookup_unit(token: &str) -> Option<ResolvedUnit> {
    let token = token.trim();
    if token.is_empty() {
        return None;
    }
    if let Some(def) = find_exact(token) {
        return Some(ResolvedUnit {
            id: def.id,
            symbol: def.symbol.to_string(),
            sig: def.sig,
            factor: def.factor,
            offset: def.offset,
            affine: def.affine,
        });
    }
    if let Some(def) = find_ci(token) {
        return Some(ResolvedUnit {
            id: def.id,
            symbol: def.symbol.to_string(),
            sig: def.sig,
            factor: def.factor,
            offset: def.offset,
            affine: def.affine,
        });
    }
    // SI prefixes on prefixable units (`kPa`, `ms`, `mL`, `mA`, …).
    for (prefix, multiplier) in PREFIXES.iter().copied() {
        if let Some(rest) = token.strip_prefix(prefix) {
            if rest.is_empty() || rest == token {
                continue;
            }
            if let Some(def) = find_exact(rest).or_else(|| find_ci(rest)) {
                if def.prefixable {
                    return Some(ResolvedUnit {
                        id: def.id,
                        symbol: format!("{prefix}{}", def.symbol),
                        sig: def.sig,
                        factor: def.factor * multiplier,
                        offset: 0.0,
                        affine: false,
                    });
                }
            }
        }
    }
    None
}

fn token_at(tokens: &[String], i: usize, k: usize) -> String {
    tokens
        .get(i + k)
        .map(|s| s.to_lowercase())
        .unwrap_or_default()
}

fn replace_phrases(tokens: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    let mut i = 0usize;
    while i < tokens.len() {
        let t = tokens[i].to_lowercase();
        let t1 = token_at(tokens, i, 1);
        let t2 = token_at(tokens, i, 2);
        // Multiword unit names → single token.
        if (t == "fl" && t1 == "oz") || (t == "fluid" && (t1 == "ounce" || t1 == "ounces")) {
            out.push("floz".into());
            i += 2;
            continue;
        }
        if t == "nautical" && (t1 == "mile" || t1 == "miles") {
            out.push("nmi".into());
            i += 2;
            continue;
        }
        if t == "light" && (t1 == "year" || t1 == "years") {
            out.push("ly".into());
            i += 2;
            continue;
        }
        if t == "astronomical" && (t1 == "unit" || t1 == "units") {
            out.push("au".into());
            i += 2;
            continue;
        }
        if t == "metric" && (t1 == "ton" || t1 == "tons" || t1 == "tonne" || t1 == "tonnes") {
            out.push("t".into());
            i += 2;
            continue;
        }
        if t == "short" && (t1 == "ton" || t1 == "tons") {
            out.push("ton".into());
            i += 2;
            continue;
        }
        if t == "long" && (t1 == "ton" || t1 == "tons") {
            out.push("longton".into());
            i += 2;
            continue;
        }
        if (t == "imperial" || t == "uk") && (t1 == "gallon" || t1 == "gallons") {
            out.push("ukgal".into());
            i += 2;
            continue;
        }
        if t == "us" && (t1 == "gallon" || t1 == "gallons") {
            out.push("gal".into());
            i += 2;
            continue;
        }
        if t == "square" || t == "sq" {
            if t1 == "root" {
                out.push("root".into());
                i += 2;
                continue;
            }
            let base = match t1.as_str() {
                "meter" | "meters" | "metre" | "metres" | "m" => "m2",
                "kilometer" | "kilometers" | "kilometre" | "kilometres" | "km" => "km2",
                "centimeter" | "centimeters" | "cm" => "cm2",
                "millimeter" | "millimeters" | "mm" => "mm2",
                "foot" | "feet" | "ft" => "ft2",
                "inch" | "inches" | "in" => "in2",
                "yard" | "yards" | "yd" => "yd2",
                "mile" | "miles" | "mi" => "mi2",
                _ => "",
            };
            if !base.is_empty() {
                out.push(base.into());
                i += 2;
                continue;
            }
        }
        if t == "cubic" || t == "cu" {
            let base = match t1.as_str() {
                "meter" | "meters" | "metre" | "metres" | "m" => "m3",
                "centimeter" | "centimeters" | "cm" => "cm3",
                "foot" | "feet" | "ft" => "ft3",
                "inch" | "inches" | "in" => "in3",
                "yard" | "yards" | "yd" => "yd3",
                _ => "",
            };
            if !base.is_empty() {
                out.push(base.into());
                i += 2;
                continue;
            }
        }
        if (t == "degree" || t == "degrees") && (t1 == "celsius" || t1 == "centigrade") {
            out.push("°C".into());
            i += 2;
            continue;
        }
        if (t == "degree" || t == "degrees") && t1 == "fahrenheit" {
            out.push("°F".into());
            i += 2;
            continue;
        }
        if (t == "degree" || t == "degrees") && t1 == "kelvin" {
            out.push("K".into());
            i += 2;
            continue;
        }
        if (t == "degree" || t == "degrees") && t1 == "rankine" {
            out.push("°R".into());
            i += 2;
            continue;
        }
        if t == "watt" && (t1 == "hour" || t1 == "hours") {
            out.push("Wh".into());
            i += 2;
            continue;
        }
        if t == "kilowatt" && (t1 == "hour" || t1 == "hours") {
            out.push("kWh".into());
            i += 2;
            continue;
        }
        if t == "pound" && t1 == "force" {
            out.push("lbf".into());
            i += 2;
            continue;
        }
        if t == "kilogram" && t1 == "force" {
            out.push("kgf".into());
            i += 2;
            continue;
        }
        if t == "british" && t1 == "thermal" && t2 == "unit" {
            out.push("BTU".into());
            i += 3;
            continue;
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

fn split_unit_tokens(text: &str) -> Vec<String> {
    // Collapse multiword phrases first on whitespace tokens, then isolate `*`, `/`, `^`.
    let raw_tokens: Vec<String> = text
        .replace('·', " * ")
        .replace('×', " * ")
        .replace(" per ", " / ")
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();
    let phrases = replace_phrases(&raw_tokens);
    let mut out = Vec::new();
    for tok in phrases {
        let mut current = String::new();
        for ch in tok.chars() {
            match ch {
                '/' | '*' | '^' => {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                    }
                    out.push(ch.to_string());
                }
                '²' | '³' => {
                    if !current.is_empty() {
                        out.push(std::mem::take(&mut current));
                    }
                    out.push("^".into());
                    out.push(if ch == '²' { "2".into() } else { "3".into() });
                }
                _ => current.push(ch),
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

#[derive(Clone, Debug)]
struct UnitExpr {
    sig: DimSig,
    factor: f64,
    offset: f64,
    affine: bool,
    symbol: String,
    single_id: Option<&'static str>,
}

fn parse_unit_expr(text: &str) -> Option<UnitExpr> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Whole-string single unit (also catches compound-looking aliases like `km/h`, `MB/s`).
    if let Some(unit) = lookup_unit(trimmed).or_else(|| lookup_unit(&trimmed.replace(' ', ""))) {
        if !trimmed.contains(' ') || find_exact(trimmed).is_some() || find_ci(trimmed).is_some() {
            return Some(UnitExpr {
                sig: unit.sig,
                factor: unit.factor,
                offset: unit.offset,
                affine: unit.affine,
                symbol: unit.symbol,
                single_id: Some(unit.id),
            });
        }
    }
    let tokens = split_unit_tokens(trimmed);
    if tokens.is_empty() {
        return None;
    }
    let mut sig: DimSig = [0; 7];
    let mut factor = 1.0f64;
    let mut factor_count = 0usize;
    let mut unit_count = 0usize;
    let mut negative = false;
    let mut pending_exp: Option<i32> = None;
    let mut offset = 0.0f64;
    let mut affine = false;
    let mut single_id: Option<&'static str> = None;
    let mut parts: Vec<(String, i32)> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        match tok {
            "*" => {
                negative = false;
                i += 1;
            }
            "/" | "per" => {
                negative = true;
                i += 1;
            }
            "^" => return None,
            "sq" | "square" => {
                pending_exp = Some(2);
                i += 1;
            }
            "cu" | "cubic" => {
                pending_exp = Some(3);
                i += 1;
            }
            _ => {
                if let Some(unit) = lookup_unit(tok) {
                    let exponent = pending_exp.take().unwrap_or(1);
                    let signed = if negative { -exponent } else { exponent };
                    if unit.affine && (factor_count > 0 || exponent != 1 || negative) {
                        return None;
                    }
                    if unit.affine {
                        offset = unit.offset;
                        affine = true;
                    }
                    let scaled = unit.factor.powi(signed);
                    if !scaled.is_finite() || scaled == 0.0 {
                        return None;
                    }
                    factor *= scaled;
                    for (d, s) in sig.iter_mut().zip(unit.sig.iter()) {
                        *d += s * signed as i8;
                    }
                    parts.push((unit.symbol.clone(), signed));
                    factor_count += 1;
                    unit_count += 1;
                    if unit_count == 1 && exponent == 1 && !negative {
                        single_id = Some(unit.id);
                    } else {
                        single_id = None;
                    }
                    i += 1;
                    continue;
                }
                // Attached exponent (`m2`, `ft3`, `cm²` handled earlier).
                let digits_start = tok
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_digit() || *c == '-')
                    .count();
                if digits_start > 0 && digits_start < tok.len() {
                    let split = tok.len() - digits_start;
                    let (base, exp_str) = tok.split_at(split);
                    if let (Some(unit), Ok(exp)) = (lookup_unit(base), exp_str.parse::<i32>()) {
                        if unit.affine {
                            return None;
                        }
                        let signed = if negative { -exp } else { exp };
                        factor *= unit.factor.powi(signed);
                        for (d, s) in sig.iter_mut().zip(unit.sig.iter()) {
                            *d += s * signed as i8;
                        }
                        parts.push((unit.symbol.clone(), signed));
                        factor_count += 1;
                        unit_count += 1;
                        single_id = None;
                        i += 1;
                        continue;
                    }
                }
                if tok == "1" {
                    i += 1;
                    continue;
                }
                return None;
            }
        }
    }
    if unit_count == 0 || !factor.is_finite() || factor <= 0.0 {
        return None;
    }
    if affine && (factor_count != 1 || unit_count != 1) {
        return None;
    }
    let symbol = if parts.len() == 1 && parts[0].1 == 1 {
        parts[0].0.clone()
    } else {
        let mut num = Vec::new();
        let mut den = Vec::new();
        for (sym, exp) in &parts {
            let format_part = |e: i32| {
                if e == 1 {
                    sym.clone()
                } else {
                    format!("{sym}^{e}")
                }
            };
            if *exp > 0 {
                num.push(format_part(*exp));
            } else if *exp < 0 {
                den.push(format_part(-*exp));
            }
        }
        let n = if num.is_empty() {
            "1".to_string()
        } else {
            num.join("·")
        };
        if den.is_empty() {
            n
        } else {
            format!("{n}/{}", den.join("·"))
        }
    };
    Some(UnitExpr {
        sig,
        factor,
        offset,
        affine,
        symbol,
        single_id,
    })
}

struct ParsedQuantity {
    base: f64,
    sig: DimSig,
    symbol: String,
    display: String,
    unit_id: Option<&'static str>,
}

fn split_glued(token: &str) -> Vec<String> {
    if parse_number(token).is_some() {
        return vec![token.to_string()];
    }
    let chars: Vec<char> = token.chars().collect();
    let mut end = 0usize;
    if !chars.is_empty() && (chars[0] == '+' || chars[0] == '-' || chars[0] == '−') {
        end = 1;
    }
    let start_digits = end;
    while end < chars.len()
        && (chars[end].is_ascii_digit() || chars[end] == '.' || chars[end] == ',')
    {
        end += 1;
    }
    if end > start_digits && end < chars.len() {
        let prefix: String = chars[..end].iter().collect();
        let suffix: String = chars[end..].iter().collect();
        if parse_number(&prefix).is_some() && !suffix.is_empty() {
            return vec![prefix, suffix];
        }
    }
    vec![token.to_string()]
}

fn parse_quantity(text: &str) -> Option<ParsedQuantity> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Do not treat a bare number or plain phrase as a quantity.
    if !trimmed.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut tokens: Vec<String> = Vec::new();
    for tok in trimmed.split_whitespace() {
        tokens.extend(split_glued(tok));
    }
    let mut terms: Vec<(f64, String)> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let Some(num) = parse_number(&tokens[i]) else {
            return None;
        };
        i += 1;
        let mut unit_tokens = Vec::new();
        while i < tokens.len() && parse_number(&tokens[i]).is_none() {
            unit_tokens.push(tokens[i].clone());
            i += 1;
        }
        if unit_tokens.is_empty() {
            if terms.is_empty() && i >= tokens.len() {
                // Single bare number: not a unit conversion.
                return None;
            }
            return None;
        }
        terms.push((num, unit_tokens.join(" ")));
    }
    if terms.is_empty() {
        return None;
    }

    let multiple = terms.len() > 1;
    let mut sig: DimSig = [0; 7];
    let mut base = 0.0f64;
    let mut display_parts = Vec::new();
    let mut unit_id: Option<&'static str> = None;
    let mut symbol = String::new();
    for (index, (num, unit_text)) in terms.iter().enumerate() {
        let expr = parse_unit_expr(unit_text)?;
        if expr.affine && multiple {
            return None;
        }
        if index == 0 {
            sig = expr.sig;
            symbol = expr.symbol.clone();
        } else if sig != expr.sig {
            return None;
        }
        base += num * expr.factor + if expr.affine { expr.offset } else { 0.0 };
        display_parts.push(format!("{} {}", format_number(*num), expr.symbol));
        if !multiple {
            unit_id = expr.single_id;
        }
    }
    if !base.is_finite() {
        return None;
    }
    Some(ParsedQuantity {
        base,
        sig,
        symbol,
        display: display_parts.join(" "),
        unit_id,
    })
}

fn counterpart_unit(id: &str) -> Option<&'static str> {
    Some(match id {
        "celsius" => "fahrenheit",
        "fahrenheit" => "celsius",
        "kelvin" => "celsius",
        "rankine" => "celsius",
        "mile" => "kilometer",
        "yard" => "meter",
        "foot" => "meter",
        "inch" => "centimeter",
        "nauticalmile" => "kilometer",
        "furlong" => "meter",
        "pound" => "kilogram",
        "ounce" => "gram",
        "stone" => "kilogram",
        "shortton" => "kilogram",
        "longton" => "kilogram",
        "carat" => "gram",
        "gallon" => "liter",
        "ukgallon" => "liter",
        "quart" => "liter",
        "pint" => "milliliter",
        "cup" => "milliliter",
        "floz" => "milliliter",
        "tablespoon" => "milliliter",
        "teaspoon" => "milliliter",
        "barrel" => "liter",
        "mph" => "kmh",
        "knot" => "kmh",
        "fps" => "mps",
        "acre" => "hectare",
        "sqfoot" => "sqmeter",
        "sqinch" => "sqcentimeter",
        "sqyard" => "sqmeter",
        "sqmile" => "sqkilometer",
        "cubicfoot" => "cubicmeter",
        "cubicinch" => "cubiccentimeter",
        "cubicyard" => "cubicmeter",
        _ => return None,
    })
}

fn unit_by_id(id: &str) -> Option<&'static UnitDef> {
    UNITS.iter().find(|u| u.id == id)
}

struct Conversion {
    result_text: String,
    result_copy: String,
    result_symbol: String,
    input_display: String,
}

fn convert(left: &ParsedQuantity, target: &UnitExpr) -> Option<Conversion> {
    if left.sig != target.sig {
        return None;
    }
    let value = (left.base - target.offset) / target.factor;
    if !value.is_finite() {
        return None;
    }
    let display = format_number(value);
    let copy_value = format_sig(value, 12);
    let result_text = format!("{display} {}", target.symbol);
    let result_copy = format!("{copy_value} {}", target.symbol);
    let full = format!("{} = {}", left.display, result_text);
    Some(Conversion {
        result_text,
        result_copy,
        result_symbol: target.symbol.clone(),
        input_display: full,
    })
}

fn split_conversion(text: &str) -> Option<(String, String, String)> {
    // Try rightmost separator `in|to|as|into` that splits into a valid quantity and unit expr.
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.len() < 3 {
        return None;
    }
    for idx in (1..tokens.len() - 1).rev() {
        let sep = tokens[idx].to_lowercase();
        if !matches!(sep.as_str(), "in" | "to" | "as" | "into") {
            continue;
        }
        let left = tokens[..idx].join(" ");
        let right = tokens[idx + 1..].join(" ");
        if parse_quantity(&left).is_some() && parse_unit_expr(&right).is_some() {
            return Some((left, right, tokens[idx].to_string()));
        }
    }
    None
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

fn conversion_item(raw: &str, conv: &Conversion, score: f32) -> ResultItem {
    let id = format!("unit:{}", encode_payload(&conv.result_copy));
    let mut item = ResultItem::new(
        id,
        conv.input_display.clone(),
        ResultCategory::UnitConversion,
        IconRef::Symbol {
            name: "ruler".into(),
        },
        score,
        PROVIDER_ID,
    )
    .with_action(copy_action(&conv.result_copy, "Copy Result", true))
    .with_action(copy_action(&conv.input_display, "Copy Conversion", false))
    .with_metadata("kind", "unit")
    .with_metadata("result", conv.result_text.clone())
    .with_metadata("copy", conv.result_copy.clone())
    .with_metadata("unit", conv.result_symbol.clone());
    item.badge = Some("Conversion".into());
    item.preview = PreviewData::Calculation {
        expression: raw.trim().to_string(),
        result: conv.input_display.clone(),
    };
    item
}

fn mismatch_item(raw: &str, left: &ParsedQuantity, right_raw: &str) -> ResultItem {
    let message = format!("Cannot convert {} to {}", left.symbol, right_raw.trim());
    let id = format!("unit-error:{}", encode_payload(raw.trim()));
    let mut item = ResultItem::new(
        id,
        message.clone(),
        ResultCategory::UnitConversion,
        IconRef::Symbol {
            name: "ruler".into(),
        },
        0.82,
        PROVIDER_ID,
    )
    .with_subtitle(raw.trim())
    .with_metadata("kind", "unit")
    .with_metadata("error", message.clone());
    item.badge = Some("Conversion".into());
    item.preview = PreviewData::Calculation {
        expression: raw.trim().to_string(),
        result: message,
    };
    item
}

pub struct UnitsProvider;

impl Default for UnitsProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl UnitsProvider {
    pub fn new() -> Self {
        Self
    }
}

impl ResultProvider for UnitsProvider {
    fn id(&self) -> &str {
        PROVIDER_ID
    }

    fn name(&self) -> &str {
        "Units & Conversions"
    }

    fn categories(&self) -> &[ResultCategory] {
        &[ResultCategory::UnitConversion]
    }

    fn query(&self, _ctx: &ProviderContext<'_>, query: &SearchQuery) -> Vec<ResultItem> {
        let raw = query.raw.trim();
        if raw.is_empty() || raw.chars().count() > 512 {
            return Vec::new();
        }
        // Explicit `<quantity> in|to|as <unit>` conversion.
        if let Some((left_text, right_text, _sep)) = split_conversion(raw) {
            let Some(left) = parse_quantity(&left_text) else {
                return Vec::new();
            };
            let Some(target) = parse_unit_expr(&right_text) else {
                return Vec::new();
            };
            if left.sig != target.sig {
                return vec![mismatch_item(raw, &left, &right_text)];
            }
            let Some(conv) = convert(&left, &target) else {
                return Vec::new();
            };
            return vec![conversion_item(raw, &conv, 0.90)];
        }
        // Single quantity: convert to a sensible counterpart (imperial → metric, °F ↔ °C …).
        let Some(left) = parse_quantity(raw) else {
            return Vec::new();
        };
        let Some(unit_id) = left.unit_id else {
            return Vec::new();
        };
        let Some(target_id) = counterpart_unit(unit_id) else {
            return Vec::new();
        };
        let Some(def) = unit_by_id(target_id) else {
            return Vec::new();
        };
        let target = UnitExpr {
            sig: def.sig,
            factor: def.factor,
            offset: def.offset,
            affine: def.affine,
            symbol: def.symbol.to_string(),
            single_id: Some(def.id),
        };
        let Some(conv) = convert(&left, &target) else {
            return Vec::new();
        };
        vec![conversion_item(raw, &conv, 0.88)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sift_core::config::AppConfig;

    fn search(text: &str) -> Vec<ResultItem> {
        let config = AppConfig::default();
        let ctx = ProviderContext {
            config: &config,
            request_id: 1,
        };
        let parsed = sift_core::ParsedQuery::parse(text);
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
        UnitsProvider::new().query(&ctx, &query)
    }

    fn convert_query(text: &str) -> (String, String) {
        let items = search(text);
        assert_eq!(
            items.len(),
            1,
            "expected one item for {text:?}, got {items:?}"
        );
        let item = &items[0];
        let full = match &item.preview {
            PreviewData::Calculation { result, .. } => result.clone(),
            other => panic!("unexpected preview {other:?}"),
        };
        (item.title.clone(), full)
    }

    fn converted_number(title: &str) -> f64 {
        let rhs = title
            .split_once('=')
            .map(|(_, right)| right)
            .unwrap_or(title)
            .trim();
        rhs.split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    fn assert_close(actual: f64, expected: f64, epsilon: f64) {
        assert!(
            (actual - expected).abs() <= epsilon,
            "expected {expected}, got {actual}"
        );
    }

    #[test]
    fn length_and_mixed_unit_conversions() {
        let (title, full) = convert_query("10 km in miles");
        assert_eq!(title, "10 km = 6.21371192237 mi");
        assert_eq!(full, "10 km = 6.21371192237 mi");

        let (title, full) = convert_query("5 ft 11 in in cm");
        assert_eq!(title, "5 ft 11 in = 180.34 cm");
        assert_eq!(full, "5 ft 11 in = 180.34 cm");

        let (title, _) = convert_query("32 ft to meters");
        assert!(title.ends_with(" m"));
        assert_close(converted_number(&title), 9.7536, 1e-9);

        let (title, _) = convert_query("54 yards");
        assert_close(converted_number(&title), 49.3776, 1e-9);

        let (title, _) = convert_query("5 miles in km");
        assert_close(converted_number(&title), 8.04672, 1e-9);
    }

    #[test]
    fn temperature_is_affine() {
        let (title, _) = convert_query("100 F to C");
        assert_close(converted_number(&title), 37.7777777778, 1e-9);
        assert!(title.ends_with("°C"));

        let (title, _) = convert_query("32C in F");
        assert_close(converted_number(&title), 89.6, 1e-9);

        let (title, _) = convert_query("98.8F");
        assert_close(converted_number(&title), 37.1111111111, 1e-9);

        let (title, _) = convert_query("340K in F");
        assert_close(converted_number(&title), 152.33, 1e-2);

        let (title, _) = convert_query("-40 C to F");
        assert_close(converted_number(&title), -40.0, 1e-9);
    }

    #[test]
    fn mass_volume_area_speed_time_angle_pressure_energy_power_frequency_digital() {
        let (title, _) = convert_query("25 lbs in kg");
        assert!(title.ends_with(" kg"));
        assert_close(converted_number(&title), 11.33980925, 1e-9);

        let (title, _) = convert_query("23 stone in kg");
        assert_close(converted_number(&title), 146.05674314, 1e-8);

        let (title, _) = convert_query("2 hours to minutes");
        assert_eq!(title, "2 h = 120 min");

        let (title, _) = convert_query("1 cup in ml");
        assert!(title.ends_with(" mL"));
        assert_close(converted_number(&title), 236.5882365, 1e-7);

        let (title, _) = convert_query("1 GB to MB");
        assert_eq!(title, "1 GB = 1000 MB");

        let (title, _) = convert_query("1 GiB to MiB");
        assert_eq!(title, "1 GiB = 1024 MiB");

        let (title, _) = convert_query("100 km/h in mph");
        assert_close(converted_number(&title), 62.1371192237, 1e-8);

        let (title, _) = convert_query("100 Mbps to MB/s");
        assert_close(converted_number(&title), 12.5, 1e-9);

        let (title, _) = convert_query("1 acre in ha");
        assert_close(converted_number(&title), 0.40468564224, 1e-9);

        let (title, _) = convert_query("180 degrees in radians");
        assert_close(converted_number(&title), std::f64::consts::PI, 1e-9);

        let (title, _) = convert_query("1 atm to psi");
        assert_close(converted_number(&title), 14.6959487755, 1e-6);

        let (title, _) = convert_query("1 kWh to kJ");
        assert_close(converted_number(&title), 3600.0, 1e-9);

        let (title, _) = convert_query("1 hp to W");
        assert_close(converted_number(&title), 745.699871582, 1e-6);

        let (title, _) = convert_query("1 GHz to MHz");
        assert_eq!(title, "1 GHz = 1000 MHz");

        let (title, _) = convert_query("1 bar to kPa");
        assert_eq!(title, "1 bar = 100 kPa");

        let (title, _) = convert_query("30 m/s in km/h");
        assert_close(converted_number(&title), 108.0, 1e-9);
    }

    #[test]
    fn single_imperial_quantity_gets_metric_counterpart() {
        let (title, _) = convert_query("25 lbs");
        assert!(title.ends_with(" kg"));
        let (title, _) = convert_query("32C");
        assert!(title.ends_with("°F"));
        let (title, _) = convert_query("1 mile");
        assert!(title.ends_with(" km"));
        assert!(search("2 hours").is_empty());
        assert!(search("10 km").is_empty());
    }

    #[test]
    fn dimension_mismatch_and_unknown_units() {
        let items = search("5 kg to miles");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Cannot convert kg to miles");
        assert!(items[0].actions.is_empty());
        assert!(search("5 kg to Tokyo").is_empty());
        assert!(search("hello world").is_empty());
        assert!(search("time in Tokyo").is_empty());
        assert!(search("100 USD to EUR").is_empty());
        assert!(search("37.5").is_empty());
    }

    #[test]
    fn items_have_actions_and_preview() {
        let items = search("10 km in miles");
        let item = &items[0];
        assert_eq!(item.category, ResultCategory::UnitConversion);
        assert_eq!(item.provider, "units");
        assert_eq!(item.actions.len(), 2);
        assert!(item.actions[0].is_primary);
        assert_eq!(item.actions[0].title, "Copy Result");
        match &item.actions[0].kind {
            ActionKind::CopyText { text } => assert_eq!(text, "6.21371192237 mi"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(item.actions[1].title, "Copy Conversion");
        match &item.actions[1].kind {
            ActionKind::CopyText { text } => assert_eq!(text, "10 km = 6.21371192237 mi"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(item.subtitle.is_none());
        assert_eq!(item.title, "10 km = 6.21371192237 mi");
        match &item.preview {
            PreviewData::Calculation { expression, result } => {
                assert_eq!(expression, "10 km in miles");
                assert_eq!(result, item.title.as_str());
                assert!(!result.contains('\n'));
            }
            other => panic!("unexpected preview {other:?}"),
        }
        assert_eq!(item.metadata.get("kind").map(String::as_str), Some("unit"));
        assert_eq!(
            item.metadata.get("result").map(String::as_str),
            Some("6.21371192237 mi")
        );
    }
}
