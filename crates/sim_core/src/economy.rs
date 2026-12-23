use crate::fixed::Fx;
use serde::{Deserialize, Serialize};

/// Continuous SupCom-style streaming resource economy for one team.
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
pub struct TeamEconomy {
    pub mass_stored: Fx,
    pub mass_capacity: Fx,
    pub energy_stored: Fx,
    pub energy_capacity: Fx,

    /// Telemetry per second from the most recent tick.
    pub mass_income: Fx,
    pub mass_drain: Fx,
    pub energy_income: Fx,
    pub energy_drain: Fx,

    /// Smooth stall-scaling factors in `[0.0, 1.0]`.
    pub mass_efficiency: Fx,
    pub energy_efficiency: Fx,
}

impl Default for TeamEconomy {
    fn default() -> Self {
        Self {
            mass_stored: Fx::from_int(650),
            mass_capacity: Fx::from_int(650),
            energy_stored: Fx::from_int(4000),
            energy_capacity: Fx::from_int(4000),
            mass_income: Fx::ZERO,
            mass_drain: Fx::ZERO,
            energy_income: Fx::ZERO,
            energy_drain: Fx::ZERO,
            mass_efficiency: Fx::ONE,
            energy_efficiency: Fx::ONE,
        }
    }
}

impl TeamEconomy {
    /// Combined construction/production efficiency = `min(mass_eff, energy_eff)`.
    #[inline]
    pub fn build_efficiency(&self) -> Fx {
        self.mass_efficiency.min(self.energy_efficiency)
    }

    /// Resolve one tick of continuous resource flow and return the resulting efficiency.
    pub fn resolve_tick(
        &mut self,
        dt: Fx,
        mass_cap: Fx,
        energy_cap: Fx,
        mass_income_per_sec: Fx,
        energy_income_per_sec: Fx,
        req_mass_drain_per_sec: Fx,
        req_energy_drain_per_sec: Fx,
    ) -> Fx {
        self.mass_capacity = mass_cap.max(Fx::from_int(100));
        self.energy_capacity = energy_cap.max(Fx::from_int(500));
        self.mass_income = mass_income_per_sec;
        self.energy_income = energy_income_per_sec;
        self.mass_drain = req_mass_drain_per_sec;
        self.energy_drain = req_energy_drain_per_sec;

        // Add incoming flow for this tick before checking drain (SupCom forgiving buffer).
        let avail_mass = self.mass_stored + mass_income_per_sec * dt;
        let avail_energy = self.energy_stored + energy_income_per_sec * dt;

        let needed_mass = req_mass_drain_per_sec * dt;
        let needed_energy = req_energy_drain_per_sec * dt;

        self.mass_efficiency = if needed_mass <= Fx::ZERO || avail_mass >= needed_mass {
            Fx::ONE
        } else if avail_mass <= Fx::ZERO {
            Fx::ZERO
        } else {
            (avail_mass / needed_mass).clamp(Fx::ZERO, Fx::ONE)
        };

        self.energy_efficiency = if needed_energy <= Fx::ZERO || avail_energy >= needed_energy {
            Fx::ONE
        } else if avail_energy <= Fx::ZERO {
            Fx::ZERO
        } else {
            (avail_energy / needed_energy).clamp(Fx::ZERO, Fx::ONE)
        };

        let eff = self.build_efficiency();

        // Deduct actual consumed resources proportional to achieved efficiency.
        let spent_mass = needed_mass * eff;
        let spent_energy = needed_energy * eff;

        self.mass_stored = (avail_mass - spent_mass).clamp(Fx::ZERO, self.mass_capacity);
        self.energy_stored = (avail_energy - spent_energy).clamp(Fx::ZERO, self.energy_capacity);
        eff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stall_scales_smoothly_instead_of_blocking() {
        let mut eco = TeamEconomy::default();
        eco.mass_stored = Fx::ZERO;
        // Income 5 M/s, requesting 10 M/s => efficiency should be exactly 0.5!
        let dt = Fx::from_ratio(1, 10);
        let eff = eco.resolve_tick(
            dt,
            Fx::from_int(650),
            Fx::from_int(4000),
            Fx::from_int(5),
            Fx::from_int(100),
            Fx::from_int(10),
            Fx::from_int(50),
        );
        assert_eq!(eff, Fx::HALF);
        assert_eq!(eco.mass_stored, Fx::ZERO);
    }
}
