-- NULL keeps negotiated defaults for users imported from Maximus or an older Imperator.
ALTER TABLE users ADD COLUMN utf8 INTEGER CHECK (utf8 IN (0, 1));
ALTER TABLE users ADD COLUMN colour_bits INTEGER CHECK (colour_bits IN (4, 8, 24));
