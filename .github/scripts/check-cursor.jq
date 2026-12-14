# Cursor reserves author fields for the name and email. The catalog allows
# metadata, while its plugin entries have a closed set of fields.
$host[0] as $plugin |
$plugin.version == $version and
($plugin.author.name | type == "string" and length > 0) and
($plugin.author | (keys - ["name", "email"]) == []) and
.metadata.version == $version and
(.plugins | length) == 1 and
(.plugins[0] |
  .name == $plugin.name and
  .description == $plugin.description and
  .source == "./" and
  (keys - ["name", "source", "description", "minClientVersions"]) == []
)
