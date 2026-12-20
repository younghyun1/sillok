//! Check that concurrent activity remains content-free and scoped to a turn.

use super::*;

fn change(label: &str) -> Activity {
    Activity {
        change: Some(label.into()),
        record: false,
    }
}

#[test]
fn round_trips_and_empties_the_turn() -> Result<(), Error> {
    let home = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let directory = home.path().join("markers");
    match note(&directory, "s1", &change("git push")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match note(&directory, "s1", &change("git push")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match note(&directory, "s1", &change("edit a secret file")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match note(&directory, "s1", &Activity::default()) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let turn = match take(&directory, "s1") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(turn.changes, vec!["git push", "file edit"]);
    assert!(
        turn.reminder()
            .is_some_and(|text| text.contains("git push, file edit") && !text.contains("secret"))
    );
    let again = match take(&directory, "s1") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert_eq!(again, Turn::default());
    Ok(())
}

#[test]
fn a_record_anywhere_in_the_turn_satisfies_it() -> Result<(), Error> {
    let home = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let directory = home.path().join("markers");
    match note(&directory, "s2", &change("gh pr merge")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match note(
        &directory,
        "s2",
        &Activity {
            change: None,
            record: true,
        },
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    match note(&directory, "s3", &change("git push")) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let turn = match take(&directory, "s2") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(turn.recorded);
    assert_eq!(turn.reminder(), None);
    let other = match take(&directory, "s3") {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    assert!(other.reminder().is_some());
    Ok(())
}

#[test]
fn ledger_size_is_bounded() -> Result<(), Error> {
    let home = match tempfile::tempdir() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let directory = home.path().join("markers");
    let session = "never-write-this-session";
    let activity = Activity {
        change: Some("sensitive arguments".into()),
        record: true,
    };
    for _ in 0..1000 {
        match note(&directory, session, &activity) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    let entries = match fs::read_dir(&directory) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let mut count = 0;
    for entry in entries {
        let file = match entry {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let metadata = match file.metadata() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        assert_eq!(metadata.len(), 0);
        let name = file.file_name();
        let name = name.to_string_lossy();
        assert!(!name.contains(session) && !name.contains("sensitive"));
        count += 1;
    }
    assert_eq!(count, 2);
    Ok(())
}
