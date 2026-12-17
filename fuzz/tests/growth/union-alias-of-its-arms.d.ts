interface ComparisonFilter {
  value: string | number | boolean;
}
//! @added
type SqlParameter = string | number | boolean;
declare function bind(parameter: SqlParameter): void;
