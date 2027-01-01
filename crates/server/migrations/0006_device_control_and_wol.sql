ALTER TABLE boards ADD COLUMN mac_address TEXT;
ALTER TABLE boards ADD COLUMN broadcast_ip TEXT;
ALTER TABLE boards ADD COLUMN subnet_cidr TEXT;

CREATE INDEX IF NOT EXISTS idx_boards_subnet_cidr
    ON boards (subnet_cidr);
