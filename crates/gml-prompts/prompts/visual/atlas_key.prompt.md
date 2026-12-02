Illustrate the supplied map-reference.png as an overhead world atlas. Match its full << width >> × << height >> pixel frame and << ratio[0] >>:<< ratio[1] >> aspect ratio. Keep all coastlines, islands, lakes and valleys in place. Paint a continuous landscape across the frame. Use a single light direction and give the terrain relief.
<% if style %>
Visual style
<< style >>
<% else %>
Use watercolor relief and fine ink detail.
<% endif %><% if setting %>
World setting
<< setting|join(". ") >>
<% endif %><% if direction %>
Art direction
<< direction >>
<% endif %><% if regions %>
Continents
Fit each landmass to its coastline. Coordinates and extents give percentages from the left and top of the reference. Region and faction IDs connect the descriptions below.
<% for r in regions %>- << r.name >> (<< r.id >>) at (<< r.anchor[0] >>%, << r.anchor[1] >>%), spanning x << r.extent[0] >>–<< r.extent[2] >>% and y << r.extent[1] >>–<< r.extent[3] >>%.<% if r.faction_id %> Ruling faction << r.faction_id >>.<% endif %> Land cover comprises << r.swatches >>.<% if r.visual_style %> << r.visual_style >><% endif %>
<% endfor %><% endif %>
Terrain swatches
<% for b in biomes %>- << b.color >> << b.terrain >><% if b.id != b.terrain %> (<< b.id >>)<% endif %><% if b.name %> — << b.name >><% endif %><% if b.description %>. << b.description >><% endif %>
<% endfor %>
Trace the pale river curves. The sand-colored lines edged in brown are trade roads. Draw each as a narrow track and put a small bridge at its marked crossing. Turn castles into compact city districts and house marks into villages. Pediments stand for temples, broken towers for ruins, arches for caves, and obelisks for landmarks. Center each structure on its symbol. Keep the entire painting unlettered, including all open land and sea.
<% if factions %>
Settlement factions
<% for f in factions %>- << f.name >> (<< f.id >>)<% if f.id in settlement_inks %>, marked << settlement_inks[f.id] >><% endif %>.<% if f.culture %> << f.culture >>.<% endif %><% if f.architecture %> << f.architecture >><% endif %>
<% endfor %><% endif %><% if lore %>
Public setting details
<% for field, entries in lore|items %>- << field|replace("_", " ")|capitalize >> — << entries|join(". ") >>
<% endfor %><% endif %><% if places %>
Named places, positioned in percentages from the left and top of the reference
<% for p in places %>- << p.name >> (<< p.kind >>) at (<< p.position[0] >>%, << p.position[1] >>%)<% if p.faction_id %>, ruled by << p.faction_id >><% endif %>
<% endfor %><% endif %>
