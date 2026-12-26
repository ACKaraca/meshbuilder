# Messages of the errors of meshbuilder-model. Identifiers are registered in
# crates/meshbuilder-model/src/error.rs.
# Turkish translation of locales/en-US/meshbuilder-model.ftl.

mb-model-mesh-invalid = Mesh bozuk: bir yüzey ya da nokta yapı kurallarına uymuyor.
mb-model-limit-exceeded = Mesh izin verilenden fazla öğe içerirdi: { $what }.
mb-model-ids-exhausted = Yeni bir nokta ya da yüzey için boş kimlik bulunamadı.
mb-model-component-id-invalid = Bu bir nokta ya da yüzey kimliği değil.
mb-model-vertex-not-found = Mesh içinde { $vertex } noktası yok.
mb-model-face-not-found = Mesh içinde { $face } yüzeyi yok.
mb-model-face-degenerate = { $face } yüzeyinin alanı ya da kullanılabilir köşesi olmadığı için düzenlenemiyor.
mb-model-distance-invalid = Mesafe sıfırdan farklı bir sayı olmalı; içe alma için pozitif olmalı.
mb-model-inset-too-large = İçe alma mesafesi { $face } yüzeyi için çok büyük.
mb-model-shape-fields = Ölçüler şekle uymuyor; ölçüler pozitif ve en çok 1.000.000 m olmalı.
mb-model-scale-zero = Ölçek çarpanları sıfırdan farklı ve en çok 1.000.000 olmalı.
mb-model-transform-out-of-range = Nesne çok uzağa düşer ya da çok büyür.
mb-model-transform-sheared = Nesne bu üst nesnenin altında yamulurdu; konum, dönüş ve ölçek bunu ifade edemez.
mb-model-hierarchy-cycle = Bir nesne kendi altına yerleştirilemez.
mb-model-hierarchy-too-deep = Sahne hiyerarşisi en çok { $max } düzey derin olabilir.
mb-model-wrong-type = Komut bu türden bir nesneyle çalışmaz.
