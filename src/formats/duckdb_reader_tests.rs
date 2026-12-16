use super::*;

/// A zoned column's cells are clocks in its zone; the writer hands DuckDB
/// the instant, whether the zone is a name or a fixed offset (a column
/// converted from `... +02:00` text names `+02:00`).
#[test]
fn a_zoned_clock_is_written_as_its_utc_instant() {
    for zone in ["+02:00", "Europe/Berlin"] {
        assert_eq!(
            local_datetime_to_utc_text("2020-07-01 09:35:48", zone).as_deref(),
            Some("2020-07-01 07:35:48+00:00"),
            "{zone}"
        );
    }
    assert_eq!(
        local_datetime_to_utc_text("2020-07-01 07:35:48", "UTC").as_deref(),
        Some("2020-07-01 07:35:48+00:00")
    );
    assert_eq!(local_datetime_to_utc_text("not a date", "+02:00"), None);
}
