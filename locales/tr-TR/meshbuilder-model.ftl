# Messages of the errors of meshbuilder-model. Identifiers are registered in
# crates/meshbuilder-model/src/error.rs.
# Turkish translation of locales/en-US/meshbuilder-model.ftl.

mb-model-mesh-invalid = Mesh bozuk: bir yüzey ya da nokta yapı kurallarına uymuyor.
mb-model-limit-exceeded = Mesh izin verilenden fazla öğe içerirdi: { $what }.
mb-model-ids-exhausted = Yeni bir nokta ya da yüzey için boş kimlik bulunamadı.
mb-model-component-id-invalid = Bu bir nokta ya da yüzey kimliği değil.
mb-model-vertex-not-found = Mesh içinde { $vertex } noktası yok.
mb-model-edge-not-found = Mesh içinde { $edge } kenarı yok.
mb-model-mesh-empty = Hiç yüzey kalmazdı. Bunun yerine nesneyi silin.
mb-model-merge-too-few = Birleştirmek için iki ya da daha çok nokta seçin.
mb-model-factor-invalid = Oran 0 ile 1 arasında olmalı.
mb-model-loop-unavailable = Döngü için kenarın yanında dört köşeli bir yüzey olmalı.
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
mb-model-setting-range = { $field } değeri izin verilen aralığın dışında.
mb-model-settings-invalid = Kayıtlı ayarlar okunamıyor.
mb-model-uv-missing = Önce doku koordinatlarını açın veya izdüşürün.
mb-model-modifier-target = Değiştiricinin ayarlarında öteki nesneyi seçin.
mb-model-modifier-target-missing = Değiştiricinin öteki nesnesi artık yok ya da mesh'i yok. Başka bir nesne seçin.
mb-model-modifier-cycle = Değiştiricilerin nesneleri birbirine döngü içinde ya da { $max } adımdan uzun bir zincirle bağlı.
mb-model-modifier-flat = Nesnenin bu eksen boyunca boyutu yok. Başka bir eksen seçin.
mb-model-boolean-open = İki nesne de yüzeyinde delik olmayan kapalı cisimler olmalı. Aynı nesnenin birbirine değen parçalarını birleştirin.
mb-model-boolean-failed = İki nesne hesaplanamayan bir biçimde birbirine değiyor. Birini biraz kaydırın.
mb-model-profile-closed = Yalnızca düzlem gibi kenarı açık bir yüzey döndürülebilir.
mb-model-profile-flat = Yüzey dönüş yolu boyunca uzanıyor. Başka bir eksen ya da bir yükseklik seçin.
mb-model-edge-shared = İkiden çok yüzeyi olan ya da iki yüzeyi ters yönlere bakan bir kenar işlemi engelliyor.
mb-model-bevel-border = İki yüzeyin arasında kalan bir kenar seçin.
mb-model-bridge-loops = Birbirinden ayrı, deliksiz iki yüzey grubu ya da iki ayrı sınır kenarı dizisi seçin.
mb-model-bridge-touches = Köprü, zaten iki yüzeyi olan kenarların üzerinden geçerdi. Önce seçili yüzeyleri içe alın.
mb-model-no-hole = Bir deliğin sınırında kenar ya da nokta seçin.
mb-model-fill-grid = Izgara için deliğin kenar sayısı çift ve en az dört olmalı.
mb-model-slice-misses = Düzlem hiçbir yüzeyi kesmiyor.
mb-model-knife-points = Kesim için iki ya da daha çok, en fazla { $max } nokta gerekir.
mb-model-knife-off-mesh = Kesimin { $point }. noktası mesh üzerinde değil.
mb-model-knife-blocked = Kesim { $point }. noktadan sonra yüzeyinden çıkıyor ya da kendisiyle kesişiyor. Geçtiği her kenara bir nokta koyun.
