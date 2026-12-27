use super::*;

const ECB: &str = include_str!("ecb.xml");

fn rates() -> Rates {
    Rates::parse(ECB.as_bytes()).unwrap()
}

fn price(minor: i64, code: &str) -> Price {
    Price {
        minor,
        currency: code.to_owned(),
    }
}

fn every(count: u16, unit: CycleUnit) -> Cycle {
    Cycle::Every { count, unit }
}

fn shown(sums: &[(&str, i64)]) -> String {
    let texts: Vec<_> = sums.iter().map(|(code, minor)| show(*minor, currency(code).unwrap(), "zh-Hans")).collect();
    texts.join(" + ")
}

fn converted(minor: i64, from: &str, to: &str) -> i64 {
    rates().convert(Fine::of(&price(minor, from)), from, to).unwrap().rounded()
}

#[test]
fn amounts_are_read_and_shown() {
    use AmountProblem::{Empty, Invalid, TooLarge, TooPrecise};
    for (text, code, expected) in [
        ("1,234.56", "USD", Ok(123_456)),
        ("1 234.5", "USD", Ok(123_450)),
        ("1\u{a0}234\u{202f}567", "RUB", Ok(123_456_700)),
        (" 38.70 ", "EUR", Ok(3870)),
        ("1234", "CNY", Ok(123_400)),
        ("0", "USD", Ok(0)),
        ("0.05", "USD", Ok(5)),
        ("100", "JPY", Ok(100)),
        ("999,999,999", "USD", Ok(99_999_999_900)),
        ("999999999", "KRW", Ok(999_999_999)),
        ("", "USD", Err(Empty)),
        ("  ", "USD", Err(Empty)),
        ("12.345", "USD", Err(TooPrecise)),
        ("100.5", "JPY", Err(TooPrecise)),
        ("10,44", "USD", Err(Invalid)),
        ("1234,567", "USD", Err(Invalid)),
        (",123", "USD", Err(Invalid)),
        (".5", "USD", Err(Invalid)),
        ("1.2.3", "USD", Err(Invalid)),
        ("-1", "USD", Err(Invalid)),
        ("$5", "USD", Err(Invalid)),
        ("1e5", "USD", Err(Invalid)),
        ("999,999,999.01", "USD", Err(TooLarge)),
        ("1000000000", "JPY", Err(TooLarge)),
        ("99999999999999999999999", "USD", Err(TooLarge)),
    ] {
        assert_eq!(parse_amount(text, currency(code).unwrap()), expected, "{text} {code}");
    }
    for (minor, code, expected) in [
        (3870, "EUR", "38.70"),
        (5, "USD", "0.05"),
        (99_999_999_900, "USD", "999999999.00"),
        (1000, "JPY", "1000"),
    ] {
        let currency = currency(code).unwrap();
        assert_eq!((typed(minor, currency).as_str(), parse_amount(expected, currency)), (expected, Ok(minor)));
    }
    for (minor, code, lang, expected) in [
        (757_379, "CNY", "zh-Hans", "¥7,573.79"),
        (1000, "JPY", "zh-Hans", "JP¥1,000"),
        (600_000, "RUB", "zh-Hans", "₽6,000.00"),
        (4999, "USD", "en", "$49.99"),
        (9900, "CNY", "en", "CN¥99.00"),
        (5, "HKD", "en", "HK$0.05"),
        (123_456, "CHF", "en", "CHF 1,234.56"),
        (1000, "JPY", "ja", "¥1,000"),
        (10_000, "KRW", "ko", "₩10,000"),
        (600_000, "RUB", "ru", "₽6\u{a0}000,00"),
    ] {
        assert_eq!(show(minor, currency(code).unwrap(), lang), expected);
    }
}

#[test]
fn the_boards_add_up() {
    let (month, year) = (every(1, CycleUnit::Month), every(1, CycleUnit::Year));
    let board = [
        (Some(price(1498, "USD")), year, Some(-2)),
        (Some(price(4999, "USD")), year, Some(3)),
        (Some(price(3870, "EUR")), month, Some(8)),
        (Some(price(1200, "USD")), month, Some(8)),
        (Some(price(1218, "USD")), year, Some(26)),
        (Some(price(9900, "CNY")), year, Some(74)),
        (Some(price(2199, "USD")), year, Some(127)),
        (Some(price(1044, "USD")), year, Some(232)),
        (None, year, Some(249)),
        (Some(price(3800, "CNY")), year, Some(313)),
        (Some(price(3000, "USD")), Cycle::Usage, None),
        (Some(price(6900, "USD")), Cycle::Once, None),
        (Some(price(50_000, "RUB")), month, Some(40)),
    ];
    let counted: Vec<_> = board
        .iter()
        .map(|(price, cycle, days)| Counted {
            price: price.as_ref(),
            cycle,
            days: *days,
        })
        .collect();
    let rates = rates();

    let all = totals(&counted, Some(&rates), Some("CNY"));
    assert_eq!(
        [&all.yearly, &all.monthly, &all.soon].map(|sums| shown(sums)),
        ["¥7,573.79", "¥631.15", "¥874.57"]
    );
    assert_eq!(shown(&all.unrated), "₽6,000.00");
    assert_eq!((all.expired, all.unpriced, all.once), (1, 1, 1));

    for (rates, to) in [(Some(&rates), None), (None, Some("CNY"))] {
        let split = totals(&counted[..12], rates, to);
        assert_eq!(
            [&split.yearly, &split.monthly, &split.soon].map(|sums| shown(sums)),
            ["¥137.00 + $613.58 + €464.40", "¥11.42 + $51.13 + €38.70", "$89.15 + €38.70"]
        );
        assert!(split.unrated.is_empty());
    }

    let rubles = totals(&counted[12..], Some(&rates), Some("CNY"));
    assert_eq!([&rubles.yearly, &rubles.soon].map(|sums| shown(sums)), ["¥0.00", "¥0.00"]);
    let custom = yearly(&price(6500, "USD"), &every(18, CycleUnit::Month)).unwrap();
    assert_eq!(shown(&[("USD", custom.rounded())]), "$43.33");
}

#[test]
fn every_cycle_has_a_yearly_amount() {
    for (cycle, expected) in [
        (every(1, CycleUnit::Month), 120_000),
        (every(3, CycleUnit::Month), 40_000),
        (every(3, CycleUnit::Year), 3333),
        (every(30, CycleUnit::Day), 121_748),
        (Cycle::Usage, 120_000),
    ] {
        assert_eq!(yearly(&price(10_000, "USD"), &cycle).unwrap().rounded(), expected, "{cycle:?}");
    }
    assert!(yearly(&price(10_000, "USD"), &Cycle::Once).is_none());
}

#[test]
fn rates_are_read() {
    let rates = rates();
    assert_eq!((rates.day.to_string().as_str(), rates.per_euro.len()), ("2026-12-23", 30));
    assert_eq!(
        ["EUR", "USD", "CNY", "IDR"].map(|code| rates.per_euro[code]),
        [1_000_000, 1_067_800, 7_157_500, 19_674_910_000]
    );
    assert!(rates.per_euro.keys().all(|code| currency(code).is_some()));
    assert!(Rates::parse(ECB.replace('\'', "\"").as_bytes()).is_some());

    let line = |code: &str| ECB.find(&format!("\t\t\t<Cube currency='{code}'")).unwrap();
    for (name, xml) in [
        ("empty", String::new()),
        ("half", ECB[..ECB.len() / 2].to_owned()),
        ("cut between two currencies", ECB[..line("CNY")].to_owned()),
        ("too few", format!("{}</Envelope>", &ECB[..line("RON")])),
        ("zero", ECB.replace("1.0678", "0")),
        ("negative", ECB.replace("1.0678", "-1.0678")),
        ("no number", ECB.replace("1.0678", "NaN")),
        ("no rate", ECB.replace(" rate='1.0678'", "")),
        ("no date", ECB.replace("2026-12-23", "yesterday")),
    ] {
        assert!(Rates::parse(xml.as_bytes()).is_none(), "{name}");
    }
}

#[test]
fn conversion_respects_the_minor_unit() {
    for (minor, from, to, expected) in [
        (1000, "JPY", "CNY", 4144),
        (1000, "JPY", "USD", 618),
        (10_000, "KRW", "CNY", 5007),
        (10_000, "KRW", "USD", 747),
        (4144, "CNY", "JPY", 1000),
        (618, "USD", "JPY", 1000),
        (5007, "CNY", "KRW", 10_000),
        (747, "USD", "KRW", 10_000),
        (1000, "JPY", "KRW", 8276),
        (500, "RUB", "RUB", 500),
    ] {
        assert_eq!(converted(minor, from, to), expected, "{minor} {from} {to}");
    }
    assert!(rates().convert(Fine::default(), "RUB", "CNY").is_none());

    let rates = Rates {
        day: jiff::civil::date(2026, 12, 23),
        per_euro: BTreeMap::from([("EUR".to_owned(), 1_000_000), ("USD".to_owned(), 1_500_000)]),
    };
    let (cent, year) = (price(1, "EUR"), every(1, CycleUnit::Year));
    let counted = || Counted {
        price: Some(&cent),
        cycle: &year,
        days: None,
    };
    let sum = |count| totals(&(0..count).map(|_| counted()).collect::<Vec<_>>(), Some(&rates), Some("USD")).yearly;
    assert_eq!((sum(1), sum(3)), (vec![("USD", 2)], vec![("USD", 5)]));
}

#[test]
fn the_home_currency_follows_the_locale() {
    let published = rates();
    for (locale, expected) in [
        ("zh-Hans-CN", "CNY"),
        ("zh-Hans", "CNY"),
        ("zh-Hant-TW", "USD"),
        ("en-US", "USD"),
        ("en", "USD"),
        ("en-GB", "GBP"),
        ("ja", "JPY"),
        ("ko", "KRW"),
        ("ru", "USD"),
        ("de-DE", "EUR"),
        ("", "USD"),
    ] {
        assert_eq!(home_currency(locale), expected, "{locale}");
        assert!(published.per_euro.contains_key(expected));
    }
    let listed: Vec<_> = targets().map(|currency| currency.code).collect();
    assert_eq!(listed.len(), published.per_euro.len());
    assert!(listed.iter().all(|code| published.per_euro.contains_key(*code)));
}
