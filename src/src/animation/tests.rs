use super::*;
use std::time::{Duration, Instant};

#[test]
fn reversal_samples_the_old_target_without_losing_velocity() {
    let now = Instant::now();
    let mut spring = Spring::new(0., 205, 0.82);
    spring.retarget(1., now, true);
    let mut reference = spring;
    let turn = now + Duration::from_millis(48);
    assert!(reference.tick(turn));
    assert!(reference.velocity() > 0.);

    spring.retarget(0., turn, true);
    assert_eq!(spring.value(), reference.value());
    assert_eq!(spring.velocity(), reference.velocity());
    assert!(spring.tick(turn + Duration::from_millis(2)));
    assert!(spring.value() > reference.value());
    assert!(spring.tick(turn + Duration::from_millis(50)));
    assert!(spring.velocity() < 0.);
    assert!(!spring.tick(turn + Duration::from_secs(5)));
    assert_eq!((spring.value(), spring.velocity()), (0., 0.));
}

#[test]
fn sampling_rate_does_not_change_the_trajectory() {
    let start = Instant::now();
    for damping in [0.75, 1., 1.2] {
        let mut direct = Spring::new(-10., 170, damping);
        direct.retarget(80., start, true);
        let mut stepped = direct;
        let end = start + Duration::from_millis(90);
        for ms in [4, 10, 18, 55, 81, 89, 90] {
            assert!(stepped.tick(start + Duration::from_millis(ms)));
        }
        assert!(direct.tick(end));
        assert!((direct.value() - stepped.value()).abs() < 1e-9);
        assert!((direct.velocity() - stepped.velocity()).abs() < 1e-9);
    }
}

#[test]
fn reduced_motion_cancels_an_in_flight_spring_immediately() {
    let now = Instant::now();
    let mut spring = Spring::new(1., 115, 0.75);
    spring.retarget(0., now, true);
    let mid = now + Duration::from_millis(15);
    assert!(spring.tick(mid));
    spring.retarget(spring.target(), mid, false);
    assert_eq!((spring.value(), spring.velocity()), (0., 0.));
    assert!(!spring.active());
    spring.retarget(1., mid, false);
    assert!(!spring.tick(mid + Duration::from_millis(16)));
    assert_eq!(spring.value(), 1.);
    spring.retarget(1.0001, mid, true);
    assert_eq!(spring.value(), spring.target());
    assert!(!spring.active());
}
