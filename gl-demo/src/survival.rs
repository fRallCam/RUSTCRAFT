//! Survival rules: health, hunger, air supply, regeneration and damage timers.
//! These rules are pure state transitions so they can be unit-tested without a window.

pub(crate) const MAX_HEALTH: i32 = 20;
pub(crate) const MAX_HUNGER: i32 = 20;
pub(crate) const MAX_AIR: f32 = 15.0;
/// Exhaustion needed before one hunger point is lost.
pub(crate) const EXHAUSTION_LIMIT: f32 = 4.0;
/// Seconds between natural healing points while well fed.
pub(crate) const REGEN_INTERVAL: f32 = 4.0;
/// Seconds between starvation damage ticks.
pub(crate) const STARVE_INTERVAL: f32 = 4.0;
/// Seconds between drowning damage ticks once the air supply is gone.
pub(crate) const DROWN_INTERVAL: f32 = 1.0;
/// A fall of at most this many blocks is harmless.
pub(crate) const FALL_DAMAGE_THRESHOLD: f32 = 3.0;
/// Hunger restored by one apple.
pub(crate) const APPLE_HUNGER: i32 = 4;
/// Time the red damage flash stays visible after a hit.
pub(crate) const HURT_FLASH_TIME: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DamageReason {
    Fall,
    Drown,
    Starve,
}

impl DamageReason {
    pub(crate) fn name(self) -> &'static str {
        match self {
            DamageReason::Fall => "FALL",
            DamageReason::Drown => "DROWN",
            DamageReason::Starve => "STARVE",
        }
    }

    pub(crate) fn death_message(self) -> &'static str {
        match self {
            DamageReason::Fall => "YOU FELL FROM A HIGH PLACE",
            DamageReason::Drown => "YOU DROWNED",
            DamageReason::Starve => "YOU STARVED TO DEATH",
        }
    }
}

/// Damage caused by landing after falling `distance` metres.
pub(crate) fn fall_damage(distance: f32) -> i32 {
    if distance <= FALL_DAMAGE_THRESHOLD {
        0
    } else {
        (distance - FALL_DAMAGE_THRESHOLD).ceil() as i32
    }
}

pub(crate) struct Survival {
    pub(crate) health: i32,
    pub(crate) hunger: i32,
    pub(crate) air: f32,
    pub(crate) exhaustion: f32,
    pub(crate) regen_timer: f32,
    pub(crate) starve_timer: f32,
    pub(crate) drown_timer: f32,
    pub(crate) hurt_flash: f32,
    pub(crate) death_reason: DamageReason,
}

impl Survival {
    pub(crate) fn new() -> Self {
        Self {
            health: MAX_HEALTH,
            hunger: MAX_HUNGER,
            air: MAX_AIR,
            exhaustion: 0.0,
            regen_timer: 0.0,
            starve_timer: 0.0,
            drown_timer: 0.0,
            hurt_flash: 0.0,
            death_reason: DamageReason::Fall,
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    /// Apply damage. Returns true when this hit kills the player.
    pub(crate) fn apply_damage(&mut self, amount: i32, reason: DamageReason) -> bool {
        if amount <= 0 || self.health <= 0 {
            return false;
        }
        self.health = (self.health - amount).max(0);
        self.hurt_flash = 1.0;
        self.death_reason = reason;
        self.health == 0
    }

    /// Eat food. Returns false when the hunger bar is already full.
    pub(crate) fn eat(&mut self, nutrition: i32) -> bool {
        if self.hunger >= MAX_HUNGER {
            return false;
        }
        self.hunger = (self.hunger + nutrition).min(MAX_HUNGER);
        true
    }

    /// Add activity exhaustion; every full bar costs one hunger point.
    pub(crate) fn add_exhaustion(&mut self, amount: f32) {
        if amount <= 0.0 || !amount.is_finite() {
            return;
        }
        self.exhaustion += amount;
        while self.exhaustion >= EXHAUSTION_LIMIT {
            self.exhaustion -= EXHAUSTION_LIMIT;
            if self.hunger > 0 {
                self.hunger -= 1;
            }
        }
    }

    /// Advance hunger/air/regen timers. `underwater` means the eyes are inside water.
    /// Returns the most recent tick damage so the caller can print it and check for death.
    pub(crate) fn tick(&mut self, dt: f32, underwater: bool) -> Option<DamageReason> {
        if self.health <= 0 {
            return None;
        }
        self.hurt_flash = (self.hurt_flash - dt / HURT_FLASH_TIME).max(0.0);
        let mut damage = None;

        if underwater {
            self.air = (self.air - dt).max(0.0);
            if self.air <= 0.0 {
                self.drown_timer += dt;
                while self.drown_timer >= DROWN_INTERVAL {
                    self.drown_timer -= DROWN_INTERVAL;
                    self.apply_damage(2, DamageReason::Drown);
                    damage = Some(DamageReason::Drown);
                }
            }
        } else {
            self.air = (self.air + dt * 6.0).min(MAX_AIR);
            self.drown_timer = 0.0;
        }

        // A well-fed player slowly heals, using up a little extra food energy.
        if self.health > 0 && self.health < MAX_HEALTH && self.hunger >= 18 {
            self.regen_timer += dt;
            while self.regen_timer >= REGEN_INTERVAL {
                self.regen_timer -= REGEN_INTERVAL;
                self.health = (self.health + 1).min(MAX_HEALTH);
                self.add_exhaustion(1.0);
            }
        } else {
            self.regen_timer = 0.0;
        }

        // An empty hunger bar hurts until the player finds food.
        if self.health > 0 && self.hunger == 0 {
            self.starve_timer += dt;
            while self.starve_timer >= STARVE_INTERVAL {
                self.starve_timer -= STARVE_INTERVAL;
                self.apply_damage(1, DamageReason::Starve);
                damage = Some(DamageReason::Starve);
            }
        } else {
            self.starve_timer = 0.0;
        }

        damage
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falling_four_blocks_hurts_one_point() {
        assert_eq!(fall_damage(0.0), 0);
        assert_eq!(fall_damage(3.0), 0);
        assert_eq!(fall_damage(3.1), 1);
        assert_eq!(fall_damage(8.0), 5);
    }

    #[test]
    fn exhaustion_drains_hunger_one_point_at_a_time() {
        let mut s = Survival::new();
        s.add_exhaustion(3.9);
        assert_eq!(s.hunger, 20);
        s.add_exhaustion(0.2);
        assert_eq!(s.hunger, 19);
        assert!((s.exhaustion - 0.1).abs() < 1e-4);
        for _ in 0..19 {
            s.add_exhaustion(4.0);
        }
        assert_eq!(s.hunger, 0);
        s.add_exhaustion(100.0);
        assert_eq!(s.hunger, 0);
    }

    #[test]
    fn eating_restores_hunger_only_when_not_full() {
        let mut s = Survival::new();
        assert!(!s.eat(APPLE_HUNGER));
        s.hunger = 10;
        assert!(s.eat(APPLE_HUNGER));
        assert_eq!(s.hunger, 14);
        s.hunger = 19;
        assert!(s.eat(APPLE_HUNGER));
        assert_eq!(s.hunger, MAX_HUNGER);
    }

    #[test]
    fn damage_flashes_and_can_kill() {
        let mut s = Survival::new();
        assert!(!s.apply_damage(5, DamageReason::Fall));
        assert_eq!(s.health, 15);
        assert_eq!(s.death_reason, DamageReason::Fall);
        assert!(s.hurt_flash > 0.9);
        s.tick(0.5, false);
        assert_eq!(s.hurt_flash, 0.0);
        assert!(s.apply_damage(100, DamageReason::Drown));
        assert_eq!(s.health, 0);
        assert_eq!(s.death_reason, DamageReason::Drown);
    }

    #[test]
    fn air_runs_out_and_drowning_deals_damage() {
        let mut s = Survival::new();
        for _ in 0..14 {
            assert_eq!(s.tick(1.0, true), None);
        }
        assert!(s.air > 0.0 && s.air < 1.1);
        assert_eq!(s.tick(1.0, true), Some(DamageReason::Drown));
        assert_eq!(s.health, 18);
        s.tick(1.0, true);
        assert_eq!(s.health, 16);
        s.tick(1.0, false);
        assert!(s.air > 5.0);
        assert_eq!(s.drown_timer, 0.0);
    }

    #[test]
    fn well_fed_players_regenerate_slowly() {
        let mut s = Survival::new();
        s.health = 10;
        s.hunger = 18;
        s.tick(3.9, false);
        assert_eq!(s.health, 10);
        s.tick(0.1, false);
        assert_eq!(s.health, 11);
        s.hunger = 17;
        s.tick(20.0, false);
        assert_eq!(s.health, 11);
    }

    #[test]
    fn an_empty_hunger_bar_starves_the_player() {
        let mut s = Survival::new();
        s.hunger = 0;
        assert_eq!(s.tick(4.0, false), Some(DamageReason::Starve));
        assert_eq!(s.health, 19);
        for _ in 0..20 {
            s.tick(4.0, false);
        }
        assert_eq!(s.health, 0);
        assert_eq!(s.death_reason, DamageReason::Starve);
    }
}
