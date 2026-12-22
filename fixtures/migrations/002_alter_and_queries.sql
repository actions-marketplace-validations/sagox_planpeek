-- Realistic follow-up migration and application query file demonstrating
-- unsafe DDL locks, non-sargable predicates, SELECT *, and deep OFFSET pagination.
ALTER TABLE orders ADD COLUMN tenant_id BIGINT NOT NULL;
ALTER TABLE orders DROP COLUMN status;

SELECT *
FROM orders o
WHERE LOWER(o.email) = 'alice@example.com'
  AND o.total_cents + 100 > 5000
  AND o.slug LIKE '%enterprise'
ORDER BY o.created_at DESC
LIMIT 25 OFFSET 1200;
