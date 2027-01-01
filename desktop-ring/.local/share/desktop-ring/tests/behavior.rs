use desktop_ring::{
    core::{Action, Snapshot, config::Config, menu},
    monitors::*,
    power::PowerAction,
};
fn screen(name: &str, model: &str, serial: &str, w: u32, h: u32, scale: f64) -> Monitor {
    Monitor {
        name: name.into(),
        make: "Maker".into(),
        model: model.into(),
        serial: serial.into(),
        width: w,
        height: h,
        refresh: 60.0,
        scale,
        modes: vec![format!("{w}x{h}@60.00Hz")],
        ..Default::default()
    }
}
fn role(m: &Monitor, x: i32) -> FixedMonitor {
    FixedMonitor {
        identity: Identity {
            make: m.make.clone(),
            model: m.model.clone(),
            serial: Some(m.serial.clone()),
            edid: None,
        },
        mode: format!("{}x{}@60", m.width, m.height),
        scale: 1.0,
        transform: 0,
        x,
        y: 0,
    }
}
#[test]
fn physical_identity_survives_connector_renaming_and_order() {
    let a = screen("DP-1", "External", "A", 1920, 1080, 1.0);
    let b = screen("eDP-1", "Panel", "B", 1920, 1080, 1.2);
    let key = setup_key(&[a.clone(), b.clone()]);
    let mut a2 = a.clone();
    a2.name = "HDMI-A-8".into();
    assert_eq!(key, setup_key(&[b, a2]));
    let mut other = a;
    other.serial = "C".into();
    assert_ne!(
        setup_key(&[other]),
        setup_key(&[screen("DP-1", "External", "A", 1920, 1080, 1.0)])
    );
}
#[test]
fn duplicate_serialless_models_are_ambiguous() {
    let a = screen("DP-1", "Same", "0x00000000", 1920, 1080, 1.0);
    let mut b = a.clone();
    b.name = "DP-2".into();
    assert!(setup_key(&[a.clone(), b.clone()]).is_none());
    let p = FixedProfile {
        name: "ambiguous".into(),
        monitors: vec![
            FixedMonitor {
                identity: Identity {
                    make: a.make.clone(),
                    model: a.model.clone(),
                    ..Default::default()
                },
                ..role(&a, 0)
            },
            FixedMonitor {
                identity: Identity {
                    make: a.make.clone(),
                    model: a.model.clone(),
                    ..Default::default()
                },
                ..role(&a, 1920)
            },
        ],
    };
    assert!(match_profile(&p, &[a, b]).is_none());
}
#[test]
fn duplicate_models_with_unique_serials_match_roles_not_ports() {
    let a = screen("DP-1", "Same", "A", 1920, 1080, 1.0);
    let b = screen("DP-2", "Same", "B", 1920, 1080, 1.0);
    let p = FixedProfile {
        name: "desk".into(),
        monitors: vec![role(&a, 0), role(&b, 1920)],
    };
    assert_eq!(match_profile(&p, &[b, a]), Some(vec![1, 0]));
}
#[test]
fn edid_distinguishes_serialless_displays() {
    let mut a = screen("DP-1", "Same", "", 1920, 1080, 1.0);
    a.edid = Some("hash-a".into());
    let mut b = a.clone();
    b.name = "DP-2".into();
    b.edid = Some("hash-b".into());
    assert!(setup_key(&[a.clone(), b.clone()]).is_some());
    let id = Identity {
        make: a.make.clone(),
        model: a.model.clone(),
        serial: None,
        edid: a.edid.clone(),
    };
    assert!(id.score(&a).is_some());
    assert!(id.score(&b).is_none());
}
#[test]
fn reused_port_does_not_match_different_hardware() {
    let a = screen("HDMI-A-1", "Home", "A", 1920, 1080, 1.0);
    let b = screen("HDMI-A-1", "University", "B", 2560, 1440, 1.0);
    let p = FixedProfile {
        name: "home".into(),
        monitors: vec![role(&a, 0)],
    };
    assert!(match_profile(&p, &[b]).is_none());
}
#[test]
fn unsupported_mode_does_not_apply() {
    let a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    let mut r = role(&a, 0);
    r.mode = "1920x1080@240".into();
    assert!(
        fixed_plan(
            &[FixedProfile {
                name: "bad".into(),
                monitors: vec![r]
            }],
            &[a]
        )
        .is_err()
    );
}
#[test]
fn tied_profiles_are_rejected() {
    let a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    let p = FixedProfile {
        name: "one".into(),
        monitors: vec![role(&a, 0)],
    };
    assert!(fixed_plan(&[p.clone(), p], &[a]).is_err());
}
#[test]
fn rotation_and_fractional_scale_change_logical_extents() {
    assert_eq!(logical_size("1920x1080@144", 1.0, 3).unwrap(), (1080, 1920));
    assert_eq!(logical_size("1920x1080@60", 1.2, 0).unwrap(), (1600, 900));
    assert_eq!(logical_size("3840x2160@60", 2.0, 1).unwrap(), (1080, 1920));
    assert!(logical_size("1920x1080@60", 1.3, 0).is_err());
    assert!(logical_size("1920x1080@60", f64::NAN, 0).is_err());
}
#[test]
fn laptop_layouts_have_touching_edges_and_centered_alignment() {
    let i = screen("eDP-1", "Panel", "I", 1920, 1080, 1.2);
    let e = screen("DP-1", "External", "E", 2560, 1440, 1.0);
    let ms = [i, e];
    let l = laptop_plan(&ms, Position::Left, 1.2).unwrap();
    assert_eq!((l[1].x, l[1].y, l[0].x, l[0].y), (0, 270, 1600, 0));
    let r = laptop_plan(&ms, Position::Right, 1.2).unwrap();
    assert_eq!((r[0].x, r[0].y, r[1].x, r[1].y), (0, 0, 2560, 270));
    let b = laptop_plan(&ms, Position::Below, 1.2).unwrap();
    assert_eq!((b[0].x, b[0].y, b[1].x, b[1].y), (0, 0, 480, 1440));
}
#[test]
fn laptop_positions_keep_the_external_row_in_left_to_right_order() {
    let panel = screen("eDP-1", "Panel", "I", 1920, 1080, 1.2);
    let mut left = screen("DP-4", "P24q-30", "A", 2560, 1440, 1.0);
    let mut right = screen("DP-5", "P24q-30", "B", 2560, 1440, 1.0);
    left.x = 1600;
    right.x = 4160;
    let ms = [panel, right, left];
    let positions = |position| {
        let rules = laptop_plan(&ms, position, 1.2).unwrap();
        validate_plan(&rules, &ms).unwrap();
        assert_eq!(rules[0].output, "DP-4");
        assert_eq!(rules[1].output, "DP-5");
        assert_eq!(rules[2].output, "eDP-1");
        rules.iter().map(|r| (r.x, r.y)).collect::<Vec<_>>()
    };
    assert_eq!(positions(Position::Right), [(0, 0), (2560, 0), (5120, 270)]);
    assert_eq!(positions(Position::Left), [(1600, 0), (4160, 0), (0, 270)]);
    assert_eq!(
        positions(Position::Below),
        [(0, 0), (2560, 0), (1760, 1440)]
    );
}
#[test]
fn mixed_external_sizes_use_configured_dimensions_and_touch_the_panel_below() {
    let panel = screen("eDP-1", "Panel", "I", 1920, 1080, 1.0);
    let landscape = screen("DP-5", "Landscape", "A", 2560, 1440, 1.25);
    let portrait = screen("DP-4", "Portrait", "B", 1920, 1080, 1.0);
    let mut preference = MonitorPreference {
        identity: role(&portrait, 0).identity,
        mode: "1920x1080@60".into(),
        scale: 1.0,
        transform: 3,
    };
    let ms = [panel, landscape, portrait];
    let layout = |position, pref| configured_laptop_plan(&ms, position, 1.2, &[pref]);
    let below = layout(Position::Below, preference.clone()).unwrap();
    assert_eq!((below[0].x, below[0].y), (0, 768));
    assert_eq!((below[1].x, below[1].y), (2048, 0));
    assert_eq!((below[2].x, below[2].y), (764, 1920));
    let right = layout(Position::Right, preference.clone()).unwrap();
    assert_eq!((right[0].x, right[0].y), (0, 384));
    assert_eq!((right[1].x, right[1].y), (2048, 0));
    assert_eq!((right[2].x, right[2].y), (3128, 510));
    preference.mode = "1920x1080@240".into();
    assert!(layout(Position::Right, preference).is_err());
}
#[test]
fn portrait_external_and_taller_panel_are_aligned_without_negative_positions() {
    let i = screen("eDP-1", "Panel", "I", 1920, 1080, 1.2);
    let mut e = screen("DP-1", "External", "E", 1920, 1080, 1.0);
    e.transform = 3;
    let l = laptop_plan(&[i, e], Position::Right, 1.2).unwrap();
    assert_eq!((l[1].x, l[1].y), (1080, 510));
}
#[test]
fn missing_or_extra_panels_do_not_offer_laptop_positions() {
    let a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    let i = screen("eDP-1", "Panel", "I", 1920, 1080, 1.0);
    let j = screen("eDP-2", "Panel", "J", 1920, 1080, 1.0);
    assert!(laptop_plan(std::slice::from_ref(&a), Position::Left, 1.0).is_err());
    assert!(laptop_plan(std::slice::from_ref(&i), Position::Left, 1.0).is_err());
    assert!(laptop_plan(&[i, j, a], Position::Left, 1.0).is_err());
}
#[test]
fn unknown_fallback_preserves_active_screens_and_enables_only_disabled_outputs() {
    let mut a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    a.x = 100;
    let mut b = screen("HDMI-A-1", "B", "B", 1920, 1080, 1.0);
    b.disabled = true;
    let plan = fallback_plan(&[a.clone(), b.clone()]);
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].x, 2020);
    assert_eq!(plan[0].output, b.name);
    assert!(validate_plan(&plan, &[a, b]).is_ok());
    assert!(validate_plan(&[], &[]).is_err());
}
#[test]
fn idempotent_layout_does_not_reapply() {
    let a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    let r = current_rule(&a);
    assert!(!needs_apply(&r, &a));
    let mut b = a;
    b.transform = 3;
    assert!(needs_apply(&r, &b));
}
#[test]
fn independent_setups_keep_independent_preferences() {
    use desktop_ring::profiles::Preferences;
    let mut p = Preferences::default();
    p.layouts.insert("home".into(), Position::Left);
    p.layouts.insert("university".into(), Position::Below);
    let restored: Preferences = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(restored.layouts["home"], Position::Left);
    assert_eq!(restored.layouts["university"], Position::Below);
}
#[test]
fn fixed_desktop_has_no_layout_actions_but_keeps_universal_menu() {
    let mut s = Snapshot::default();
    s.displays.profile = "Desk".into();
    let m = menu::build(&s, &Config::default());
    let ids: Vec<_> = m.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(
        ids,
        ["displays", "audio-output", "audio-input", "bluetooth"]
    );
    assert!(m.entries[0].submenu().unwrap().entries.is_empty());
}
#[test]
fn displays_open_the_editor_directly_when_it_is_the_only_choice() {
    let mut s = Snapshot::default();
    s.displays.setup = Some("desk".into());
    s.displays.monitors = vec![
        screen("DP-1", "A", "1", 2560, 1440, 1.0),
        screen("DP-2", "B", "2", 2560, 1440, 1.0),
    ];
    let displays = menu::build(&s, &Config::default()).entries.remove(0);
    assert!(matches!(displays.choice, menu::Choice::Arrange));
    s.displays.switchable = true;
    s.displays.position = Some(Position::Below);
    let displays = menu::build(&s, &Config::default()).entries.remove(0);
    let entries = &displays.submenu().unwrap().entries;
    let active: Vec<_> = entries.iter().filter(|e| e.active).collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].label, "Below");
}
#[test]
fn a_connecting_device_never_holds_back_locking() {
    let mut s = Snapshot::default();
    s.power.available = true;
    s.power.can_suspend = true;
    s.busy = Some("/org/bluez/hci0/dev_1".into());
    assert!(system(&s).iter().all(|e| e.enabled));
    s.busy = Some(PowerAction::Restart.label().into());
    assert!(system(&s).iter().all(|e| !e.enabled));
}
fn system(s: &Snapshot) -> Vec<menu::Entry> {
    let m = menu::build(s, &Config::default());
    let system = m.entries.iter().find(|e| e.id == "system").unwrap();
    system.submenu().unwrap().entries.clone()
}
#[test]
fn only_actions_that_end_the_session_ask_for_confirmation() {
    let mut s = Snapshot::default();
    s.power.available = true;
    let entries = system(&s);
    let asks: Vec<_> = entries
        .iter()
        .map(|e| match &e.choice {
            menu::Choice::Run {
                confirm,
                close: true,
                ..
            } => (e.label.as_str(), *confirm),
            other => panic!("{}: {other:?}", e.label),
        })
        .collect();
    assert_eq!(
        asks,
        [
            ("Lock", false),
            ("Sleep", false),
            ("Log out", true),
            ("Restart", true),
            ("Shut down", true),
        ]
    );
    assert!(!entries[1].enabled, "sleep needs a verified lock");
    s.power.can_suspend = true;
    let entries = system(&s);
    assert!(entries[1].enabled);
    assert!(matches!(
        entries[1].choice,
        menu::Choice::Run {
            action: Action::Power {
                action: PowerAction::Sleep
            },
            ..
        }
    ));
}
#[test]
fn menu_pagination_preserves_all_entries() {
    let m = menu::Menu {
        id: "root".into(),
        label: "test".into(),
        entries: (0..30)
            .map(|i| {
                menu::Entry::new(
                    &i.to_string(),
                    "device",
                    menu::Symbol::Bluetooth,
                    menu::Choice::Nothing,
                )
            })
            .collect(),
        ..Default::default()
    };
    let mut p = menu::paged(&m);
    let mut count = 0;
    loop {
        assert!(p.entries.len() <= 8);
        count += p.entries.iter().filter(|e| e.submenu().is_none()).count();
        if let Some(next) = p.entries.iter().find_map(|e| e.submenu().cloned()) {
            p = next;
        } else {
            break;
        }
    }
    assert_eq!(count, 30);
}
#[test]
fn every_device_submenu_is_paginated_and_keeps_each_device_once() {
    use desktop_ring::{audio, bluetooth};
    let mut s = Snapshot::default();
    let mut devices = vec!["/org/bluez/hci0".to_string()];
    s.bluetooth.adapters.push(bluetooth::Adapter {
        path: devices[0].clone(),
        label: "Adapter".into(),
        powered: true,
    });
    for i in 0..12 {
        let path = format!("/org/bluez/hci0/dev_{i}");
        s.bluetooth.devices.push(bluetooth::Device {
            path: path.clone(),
            address: format!("00:00:00:00:00:{i:02X}"),
            label: format!("Headset {i}"),
            connected: i == 0,
            audio: true,
            kind: Default::default(),
            battery: None,
        });
        devices.push(path);
    }
    for i in 0..10 {
        let identity = format!("sink-{i}");
        let sink: audio::Device = serde_json::from_value(serde_json::json!({
            "name": format!("alsa_output.{i}"),
            "identity": identity,
            "label": format!("Speaker {i}"),
            "available": true,
            "active": i == 0,
            "muted": false,
            "volume": 50,
        }))
        .unwrap();
        s.audio.outputs.push(sink);
        devices.push(identity);
    }
    fn visit(m: &menu::Menu, ids: &mut Vec<String>) {
        assert!(m.entries.len() <= 8, "{}: {}", m.id, m.entries.len());
        for e in &m.entries {
            ids.push(e.id.clone());
            if let Some(submenu) = e.submenu() {
                visit(submenu, ids);
            }
        }
    }
    let mut ids = vec![];
    visit(&menu::paged(&menu::build(&s, &Config::default())), &mut ids);
    for device in &devices {
        assert_eq!(ids.iter().filter(|id| *id == device).count(), 1, "{device}");
    }
}
#[test]
fn lua_ipc_never_generates_disable_or_untrusted_code() {
    let a = screen("DP-1", "A", "A", 1920, 1080, 1.0);
    let mut r = current_rule(&a);
    let code = desktop_ring::monitors::ipc::lua_rule(&r).unwrap();
    assert!(code.contains("disabled=false"));
    r.output = "DP-1\"}; os.execute('bad')".into();
    assert!(desktop_ring::monitors::ipc::lua_rule(&r).is_err());
}

#[test]
fn precise_physical_profile_beats_generic_model_profile() {
    let m = screen("DP-1", "Model", "real-serial", 1920, 1080, 1.0);
    let exact = FixedProfile {
        name: "physical".into(),
        monitors: vec![role(&m, 0)],
    };
    let mut generic = exact.clone();
    generic.name = "generic".into();
    generic.monitors[0].identity.serial = None;
    let selected = fixed_plan(&[generic, exact], &[m]).unwrap().unwrap();
    assert_eq!(selected.0, "physical");
}

#[test]
fn laptop_specific_modes_are_selected_by_physical_identity() {
    let i = screen("eDP-1", "Panel", "I", 1920, 1080, 1.2);
    let mut e = screen("DP-9", "Home", "H", 1920, 1080, 1.0);
    e.modes.push("1920x1080@100.00Hz".into());
    let preference = MonitorPreference {
        identity: Identity {
            make: e.make.clone(),
            model: e.model.clone(),
            serial: Some(e.serial.clone()),
            edid: None,
        },
        mode: "1920x1080@100".into(),
        scale: 1.0,
        transform: 0,
    };
    let rules = configured_laptop_plan(&[i, e], Position::Below, 1.2, &[preference]).unwrap();
    assert_eq!(rules[0].mode, "1920x1080@100");
    assert_eq!(rules[1].x, 160);
}
