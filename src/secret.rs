use zeroize::Zeroizing;

pub struct Secret(Zeroizing<String>);

impl Secret {
    /**
     * Take over a password.
     */
    pub fn new(text: impl Into<String>) -> Self {
        Self(Zeroizing::new(text.into()))
    }

    /**
     * The real value. Use it only where it is handed to Oracle or Windows.
     */
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    /**
     * Print a fixed word instead of the password.
     */
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(hidden)")
    }
}
