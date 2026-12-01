//! Calendar dates and times in `core::time`: UTC by arithmetic, local time through the
//! system's time zones, formatting and RFC 3339.

mod common;

use common::run;

#[test]
fn dates_and_times() {
    let out = run(
        r#"
use core::env;
use core::io;
use core::process::Command;
use core::time;
use core::time::{Date, DateTime, Duration, Month, SystemTime, Weekday};

fn main(args: Vec<String>) -> Result<(), io::Error> {
    if args.len() > 1 {
        // a child with its own TZ: how a fixed moment looks there
        let winter = SystemTime::from_unix(1700000000, 0).to_local();
        let summer = SystemTime::from_unix(1690000000, 0).to_local();
        println("{} {} {}", winter, summer, winter.format("%:z %z"));
        return Ok(());
    }
    for seconds in [0i64, 951782400, 2147483648, -62135596800, -1, 1700000000] {
        let t = SystemTime::from_unix(seconds, 0).to_utc();
        println("{} {} {} day {}", seconds, t, t.weekday(), t.date.ordinal());
    }
    println("{}", SystemTime::from_unix(1700000000, 123456789).to_utc());
    println("{} {}", Date::new(2024, 2, 29), Date::new(2023, 2, 29));
    println("{} {} {}", Date::new(2023, 4, 31), Date::new(2023, 13, 1), Date::new(2023, 12, 31));
    let d = Date::new(2026, 11, 30).unwrap();
    println("{} {} {} {}", d.weekday(), d.ordinal(), d.month(), d.add_days(32));
    println("{} {}", d.days_until(Date::new(2027, 1, 1).unwrap()), d.add_days(-366));
    println("{} {}", Date::parse("1999-12-31"), Date::parse("1999-1-31"));
    println("{} {} {}", time::is_leap_year(1900), time::is_leap_year(2000), time::days_in_month(2024, Month::February));
    println("{} {}", Month::from_number(9).unwrap().short_name(), Weekday::Sunday.number());

    let p = DateTime::parse_rfc3339("2026-11-30T10:11:00.25+01:00").unwrap();
    println("{} | {} | {}", p, p.to_utc(), p.to_offset(-18000));
    println("{}", p == DateTime::parse_rfc3339("2026-11-30T09:11:00.25Z").unwrap());
    println("{}", p < DateTime::parse_rfc3339("2026-11-30T09:11:01Z").unwrap());
    println("{} {}", DateTime::parse_rfc3339("2026-11-30 10:11:00z"), DateTime::parse_rfc3339("2026-11-30T25:00:00Z"));
    println("{} {}", DateTime::parse_rfc3339("2026-11-30T10:11Z"), DateTime::parse_rfc3339("2026-11-30T10:11:00+0100"));
    println("{}", p.format("%Y-%m-%d %H:%M:%S.%3f %z %Z | %A %a %B %b %e %j %I%p %y %% %s | %F %T %9f %6f"));
    println("{}", (p + Duration::from_secs(86400 * 31)).format("%F %T %:z"));
    println("{}", (p - Duration::from_millis(250)).format("%T.%3f"));
    println("{}", DateTime::from_system_time(SystemTime::from_unix(0, 0), 19800).format("%c %F %T %:z"));

    println("utc offset: {}", time::now_utc().offset);
    system_checks()
}

/// What the system itself says: its clock agrees with `date`, and a fixed moment in other
/// time zones, which `TZ` names.
#[cfg(family = "unix")]
fn system_checks() -> Result<(), io::Error> {
    // the clock agrees with `date`
    let ours = time::now_utc().to_system_time().unix_seconds();
    let theirs = Command::new("date").arg("-u").arg("+%s").read()?.parse_int().unwrap();
    println("clock agrees: {}", ours - theirs <= 2 && theirs - ours <= 2);
    let exe = env::current_exe()?;
    for zone in ["Asia/Kolkata", "America/St_Johns", "UTC"] {
        print("{}: {}", zone, Command::new(exe.as_str()).arg("child").env("TZ", zone).read()?);
        println("");
    }
    Ok(())
}

/// Windows has no `date` to compare with, and its C library knows no zone names.
#[cfg(os = "windows")]
fn system_checks() -> Result<(), io::Error> {
    Ok(())
}
"#,
    );
    assert_eq!(out.code, 0, "{}", out.stderr);
    let expected = if cfg!(windows) { &EXPECTED[..EXPECTED.find("clock agrees").unwrap()] } else { EXPECTED };
    assert_eq!(out.stdout, expected);
}

const EXPECTED: &str = "\
0 1970-01-01T00:00:00Z Thursday day 1
951782400 2000-02-29T00:00:00Z Tuesday day 60
2147483648 2038-01-19T03:14:08Z Tuesday day 19
-62135596800 0001-01-01T00:00:00Z Monday day 1
-1 1969-12-31T23:59:59Z Wednesday day 365
1700000000 2023-11-14T22:13:20Z Tuesday day 318
2023-11-14T22:13:20.123456789Z
Some(2024-02-29) None
None None Some(2023-12-31)
Monday 334 November 2027-01-01
32 2025-11-29
Some(1999-12-31) None
false true 29
Sep 7
2026-11-30T10:11:00.25+01:00 | 2026-11-30T09:11:00.25Z | 2026-11-30T04:11:00.25-05:00
true
true
Some(2026-11-30T10:11:00Z) None
None None
2026-11-30 10:11:00.250 +0100 +01:00 | Monday Mon November Nov 30 334 10AM 26 % 1796029860 | 2026-11-30 10:11:00 250000000 250000
2026-12-31 10:11:00 +01:00
10:11:00.000
%c 1970-01-01 05:30:00 +05:30
utc offset: 0
clock agrees: true
Asia/Kolkata: 2023-11-15T03:43:20+05:30 2023-07-22T09:56:40+05:30 +05:30 +0530
America/St_Johns: 2023-11-14T18:43:20-03:30 2023-07-22T01:56:40-02:30 -03:30 -0330
UTC: 2023-11-14T22:13:20Z 2023-07-22T04:26:40Z +00:00 +0000
";
