-- Where a device is, for the globe: the time zone it reports, and a place
-- (JSON: lat, lon, name) someone on this device chose for it.
ALTER TABLE devices ADD COLUMN time_zone TEXT;
ALTER TABLE devices ADD COLUMN place TEXT;
