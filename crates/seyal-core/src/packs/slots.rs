//! What packs keep about one agent: opaque to core, which only holds the box next to its own
//! record of that agent.
//!
//! A slot is a type the pack defines. It lives in the agent's record, under the same lock, so a
//! pack can decide on core's fields and its own in one step (a queued reply is typed only while
//! nobody holds the agent), and it goes when the record goes: a successor under the same name
//! starts with none.

use std::any::Any;

/// One value per slot type; a slot nobody wrote does not exist.
#[derive(Default)]
pub(crate) struct Slots(Vec<Box<dyn Any + Send>>);

impl Slots {
    /// The slot of type `T`, if one was made.
    pub(crate) fn get<T: Any>(&self) -> Option<&T> {
        self.0.iter().find_map(|s| (**s).downcast_ref())
    }

    /// The slot of type `T`, made with its default on first use.
    pub(crate) fn get_mut<T: Any + Send + Default>(&mut self) -> &mut T {
        let at = match self.0.iter().position(|s| (**s).is::<T>()) {
            Some(at) => at,
            None => {
                self.0.push(Box::<T>::default());
                self.0.len() - 1
            }
        };
        (*self.0[at])
            .downcast_mut()
            .unwrap_or_else(|| unreachable!("the slot at this place was found or made as a T"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    struct Budget(u32);
    impl Default for Budget {
        fn default() -> Self {
            Budget(5)
        }
    }

    #[test]
    fn a_slot_is_made_once_with_its_default_and_kept_by_type() {
        let mut s = Slots::default();
        assert_eq!(s.get::<Budget>(), None);
        s.get_mut::<Budget>().0 -= 1;
        s.get_mut::<String>().push('x');
        assert_eq!(s.get_mut::<Budget>(), &Budget(4));
        assert_eq!(s.get::<String>().map(String::as_str), Some("x"));
        assert_eq!(s.0.len(), 2);
    }
}
