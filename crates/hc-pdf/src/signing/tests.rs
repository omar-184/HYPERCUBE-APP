use lopdf::dictionary;

use super::*;
use crate::markup::Area;

/// 2026-12-30 10:00.
const NOW: i64 = 1_798_624_800;

fn page(count: usize) -> Vec<u8> {
    let size = crate::PageSize {
        width: 400.0,
        height: 300.0,
    };
    let blank = crate::Document::blank(&vec![size; count]).unwrap();
    blank.to_bytes().unwrap()
}

fn area(x: f32) -> Area {
    Area {
        page: 1,
        x,
        y: 0.6,
        w: 0.4,
        h: 0.2,
    }
}

fn order(place: Place, shown: &[String]) -> Order<'_> {
    Order {
        place,
        reason: "",
        shown,
        now: NOW,
    }
}

/// Certificates from OpenSSL, all with the password "secret": the key can
/// only be read when their kind is known.
fn sample(name: &str) -> Identity {
    let path = format!("{}/tests/data/{name}.pfx", env!("CARGO_MANIFEST_DIR"));
    Identity::open(&std::fs::read(path).unwrap(), "secret").unwrap()
}

#[test]
fn a_made_certificate_opens_with_its_password_only() {
    let file = Identity::make("منى علي", "mona@example.org", "s3cret", NOW).unwrap();
    let who = Identity::open(&file, "s3cret").unwrap();
    assert_eq!(who.name(), "منى علي");
    assert_eq!(who.issuer(), "منى علي");
    assert!(who.is_own());
    assert!(who.until() > NOW + 4 * 365 * 86_400);
    let wrong = Identity::open(&file, "other").unwrap_err().to_string();
    assert_eq!(wrong, "the password is not right");
    let other = Identity::open(b"%PDF-1.4", "x").unwrap_err().to_string();
    assert!(other.contains("not a certificate file"), "{other}");
    for (name, mail, key) in [("", "", "x"), ("Mona", "", ""), ("Mona", "nothing", "x")] {
        assert!(Identity::make(name, mail, key, NOW).is_err());
    }
    // Without a certificate that lasts, nothing is signed.
    let shown = ["Mona".to_owned()];
    let mut late = order(Place::Area(area(0.1)), &shown);
    late.now = who.until() + 1;
    assert!(sign(&page(1), &who, &late).is_err());
    assert!(sign(&page(1), &who, &order(late.place.clone(), &shown)).is_ok());
}

#[test]
fn every_kind_of_key_signs_and_a_change_shows() {
    for kind in ["rsa", "p256", "p384", "old"] {
        let who = sample(kind);
        let shown = ["Mona Ali".to_owned(), "2026-12-30".to_owned()];
        let mut wanted = order(Place::Area(area(0.1)), &shown);
        wanted.reason = "I agree (موافق)";
        let made = sign(&page(2), &who, &wanted).unwrap();
        let [one] = &signatures(&made).unwrap()[..] else {
            panic!("{kind}")
        };
        assert_eq!(
            (one.state.clone(), one.later),
            (State::Intact, Later::Nothing)
        );
        assert_eq!((one.name.as_str(), one.page), ("Mona Ali", 1), "{kind}");
        assert_eq!(
            (one.reason.as_str(), one.time),
            ("I agree (موافق)", Some(NOW))
        );
        assert!(one.own && !one.weak && !one.stamp && !one.out_of_date);
        // Any byte that is covered counts: here the name of the reason.
        let mut changed = made.clone();
        let at = made.windows(7).position(|w| w == b"/Reason").unwrap();
        changed[at + 10] = if changed[at + 10] == b'0' { b'1' } else { b'0' };
        assert_eq!(signatures(&changed).unwrap()[0].state, State::Changed);
        // And so does the signature.
        let at = made.windows(9).position(|w| w == b"/Contents").unwrap();
        let mut changed = made.clone();
        let digit = at + 1500;
        changed[digit] = if changed[digit] == b'0' { b'1' } else { b'0' };
        assert_ne!(signatures(&changed).unwrap()[0].state, State::Intact);
        // The file opens and shows the signature.
        crate::Document::from_bytes(made).unwrap();
    }
}

#[test]
fn a_second_signature_keeps_the_first() {
    let shown = ["Mona Ali".to_owned()];
    let first = sign(
        &page(1),
        &sample("p256"),
        &order(Place::Area(area(0.05)), &shown),
    )
    .unwrap();
    let both = sign(
        &first,
        &sample("rsa"),
        &order(Place::Area(area(0.5)), &shown),
    )
    .unwrap();
    assert!(both.starts_with(&first));
    let found = signatures(&both).unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|s| s.state == State::Intact));
    assert_eq!(found[0].later, Later::Signatures);
    assert_eq!(found[1].later, Later::Nothing);
    assert_ne!(found[0].field, found[1].field);
}

#[test]
fn a_field_made_for_it_can_be_signed_once() {
    let form = crate::forms::add_field(
        &page(1),
        "Doctor",
        &crate::forms::NewKind::Signature,
        area(0.1),
    )
    .unwrap();
    assert!(signatures(&form).unwrap().is_empty());
    let shown = ["Mona Ali".to_owned()];
    let there = || order(Place::Field("Doctor".into()), &shown);
    let made = sign(&form, &sample("p256"), &there()).unwrap();
    let found = signatures(&made).unwrap();
    assert_eq!((found[0].field.as_str(), found[0].page), ("Doctor", 1));
    let again = sign(&made, &sample("p256"), &there()).unwrap_err();
    assert!(again.to_string().contains("signed already"), "{again}");
    let none = order(Place::Field("Nobody".into()), &shown);
    assert!(sign(&form, &sample("p256"), &none).is_err());
}

/// Adds to the end of a signed file, as other programs do.
fn add_behind(signed: &[u8], change: impl FnOnce(&mut lopdf::Document)) -> Vec<u8> {
    let was = lopdf::Document::load_mem(signed).unwrap();
    let mut file = lopdf::IncrementalDocument::create_from(signed.to_vec(), was.clone());
    let mut now = was.clone();
    change(&mut now);
    for (id, object) in &now.objects {
        if was.objects.get(id) != Some(object) {
            file.new_document.objects.insert(*id, object.clone());
        }
    }
    file.new_document.max_id = now.max_id;
    let mut out = Vec::new();
    file.save_to(&mut out).unwrap();
    assert!(out.starts_with(signed));
    out
}

#[test]
fn what_is_added_after_signing_shows() {
    let shown = ["Mona Ali".to_owned()];
    let made = sign(
        &page(1),
        &sample("p256"),
        &order(Place::Area(area(0.1)), &shown),
    )
    .unwrap();
    // A drawing over the page.
    let drawn = add_behind(&made, |doc| {
        let page = doc.get_pages()[&1];
        let new = doc.add_object(lopdf::Stream::new(
            Default::default(),
            b"0 0 9 9 re f".into(),
        ));
        doc.get_dictionary_mut(page).unwrap().set("Contents", new);
    });
    let found = signatures(&drawn).unwrap();
    assert_eq!(
        (found[0].state.clone(), found[0].later),
        (State::Intact, Later::Content)
    );
    // A box over the page.
    let noted = add_behind(&made, |doc| {
        let page = doc.get_pages()[&1];
        let note = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Square",
            "Rect" => vec![0.into(), 0.into(), 99.into(), 99.into()],
        });
        crate::forms::onto_page(doc, page, note).unwrap();
    });
    assert_eq!(signatures(&noted).unwrap()[0].later, Later::Content);
    // Something nobody sees.
    let told = add_behind(&made, |doc| {
        let extra = doc.add_object(dictionary! { "Type" => "DSS" });
        doc.catalog_mut().unwrap().set("DSS", extra);
    });
    assert_eq!(signatures(&told).unwrap()[0].later, Later::Signatures);
}

#[test]
fn a_locked_file_must_be_unlocked_first() {
    let locked = crate::secure::protect(&page(1), "", "owner", Default::default()).unwrap();
    let shown = ["Mona Ali".to_owned()];
    let told = sign(
        &locked,
        &sample("p256"),
        &order(Place::Area(area(0.1)), &shown),
    );
    assert!(told.is_err());
}
