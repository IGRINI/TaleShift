<% if regions %>Fit each mainland's terrain and architecture inside its coastline in the reference. Positions are percentages from the left and top of the image. Region and faction names identify these areas. Leave all lettering to the map viewer.
<% for region in regions %>Landmass << region.id >> at (<< region.anchor[0] >>%, << region.anchor[1] >>%), spanning x << region.extent[0] >>–<< region.extent[2] >>% and y << region.extent[1] >>–<< region.extent[3] >>%.<% if region.faction_id %> Ruling faction ID << region.faction_id >>.<% endif %> Terrain swatches cover << region.swatches >>. << region.appearance >>
<% endfor %>
<% endif %>Paint a continuous overhead landscape across the entire reference frame. Keep the coastlines, islands, lakes and valleys in place. Turn the flat swatches into relief with one light direction, forest canopies with clearings, mountain ridges that descend into foothills, and quiet shallows along the coast. Follow the requested art medium. For an unspecified style use watercolor relief and fine ink detail.

Trace the pale river curves. The sand-colored lines edged in brown are trade roads. Draw each as a narrow track and put a small bridge at its marked crossing. Turn castles into compact city districts and house marks into villages. Pediments stand for temples, broken towers for ruins, arches for caves, and obelisks for landmarks. Center each structure on its symbol. Keep the entire painting unlettered, including all open land and sea.

Terrain swatches identify << terrain >>.
<< factions >><% if materials %> Materials and construction in this setting include << materials >>.<% endif %>
