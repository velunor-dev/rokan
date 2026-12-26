//! Replacing a panel may mount its successor first. Only a new claim promotes an owner.

#[derive(Default)]
pub(crate) struct Claims(Vec<(String, Option<String>)>);

impl Claims {
    pub fn target(&self) -> Option<&str> {
        self.0.last()?.1.as_deref()
    }

    pub fn claim(&mut self, owner: String, connection: Option<String>) {
        self.release(&owner);
        self.0.push((owner, connection));
    }

    pub fn follow(&mut self, owner: &str, connection: Option<String>) {
        if let Some((_, target)) = self.0.iter_mut().find(|(id, _)| id == owner) {
            *target = connection;
        }
    }

    pub fn release(&mut self, owner: &str) {
        self.0.retain(|(id, _)| id != owner);
    }

    pub fn holds(&self, owner: &str) -> bool {
        self.0.iter().any(|(id, target)| id == owner && target.as_deref() == self.target())
    }
}
