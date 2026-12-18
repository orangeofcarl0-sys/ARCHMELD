-- Graph coverage filters (kind/role) select a bounded snapshot and are served
-- by scanning its rows; the three secondary indexes copied the long
-- project/snapshot/entity identifiers on every row and dominated small
-- snapshot databases. Keep the name/source/target indexes used by lookups and
-- traversal; drop the kind/role indexes to shrink the representation.
DROP INDEX IF EXISTS entities_by_kind;
DROP INDEX IF EXISTS entities_by_role;
DROP INDEX IF EXISTS relations_by_kind;
