# Техническое задание: Система движения и стрельбы для FPS на Rust/Bevy

**Цель:** Реализовать отзывчивую, производительную и детерминированную систему движения персонажа и стрельбы с баллистикой для сетевого шутера уровня BattleBit (до 254 игроков, 60 Hz simulation tick).

**Ключевой принцип:** Всё — данные. Никаких "классов игрока". Только ECS-компоненты, системы и чистая математика.

---

## Часть 1. Архитектурные принципы

### 1.1. Разделение simulation и rendering

Это **критически важно** для сетевого шутера. В Bevy это реализуется через два разных `Schedule`:

```rust
// Фиксированный тикрейт физики/логики — 60 Hz (16.666 мс)
// Детерминированный, не зависит от FPS
app.add_systems(FixedUpdate, (
    input_system,
    movement_system,
    ground_check_system,
    stance_system,
    fire_system,
    recoil_system,
    spread_system,
    ballistic_system,
    hit_registration_system,
    suppression_system,
).chain());

// Rendering — настолько часто, насколько может GPU
app.add_systems(Update, (
    camera_spring_system,
    weapon_sway_system,
    ik_system,
    interpolation_system, // для других игроков
    visual_effects_system,
));
```

### 1.2. Детерминированность

Для клиент-серверной архитектуры и replay-системы **все вычисления должны быть детерминированными**:
- Используйте `f32` везде (или фиксированную точку `fixed::FixedI32` для критичных мест).
- Никакого `rand::thread_rng()` в simulation — только seeded RNG (`rand_chacha::ChaCha8Rng`), синхронизированный между клиентом и сервером.
- Никаких `HashMap` с неупорядоченной итерацией в simulation — используйте `BTreeMap` или `IndexMap`.

### 1.3. Data-Oriented Design

Bevy ECS уже даёт вам SoA-раскладку в памяти. Используйте это:
- Держите компоненты **маленькими** (16-64 байта).
- Избегайте `String`, `Vec<T>` в компонентах, используемых в горячих системах. Используйте `Handle<T>` или индексы.
- Для массивов данных (например, паттерн отдачи) — `Arc<[f32]>` или статические слайсы.

---

## Часть 2. Модель движения

### 2.1. Компоненты

```rust
/// Базовая трансформация (уже есть в Bevy)
/// Transform { translation, rotation, scale }

/// Физическое состояние
#[derive(Component)]
pub struct Velocity {
    pub linear: Vec3,    // м/с
    pub angular: Vec3,   // рад/с
}

/// Параметры движения персонажа (конфигурация из RON/JSON)
#[derive(Component, Clone)]
pub struct MovementConfig {
    pub walk_speed: f32,        // 3.5 м/с
    pub sprint_speed: f32,      // 6.5 м/с
    pub crouch_speed: f32,      // 1.8 м/с
    pub prone_speed: f32,       // 0.9 м/с
    pub jump_velocity: f32,     // 5.0 м/с
    pub gravity: f32,           // -19.62 м/с² (усиленная для "тяжести")
    pub ground_accel: f32,      // 60.0 — как быстро разгоняется на земле
    pub air_accel: f32,         // 12.0 — ограниченный контроль в воздухе
    pub ground_friction: f32,   // 8.0
    pub air_drag: f32,          // 0.3
    pub lean_angle: f32,        // 15° в радианах
    pub lean_speed: f32,        // скорость наклона
}

/// Текущее состояние стойки
#[derive(Component, Default, Clone, Copy, PartialEq)]
pub enum Stance {
    #[default] Standing,
    Crouching,
    Prone,
    Sprinting,
}

/// Буфер ввода (пишется input_system, читается movement_system)
#[derive(Component, Default)]
pub struct InputBuffer {
    pub move_input: Vec2,      // WASD, нормализованный
    pub jump_pressed: bool,
    pub crouch_pressed: bool,
    pub sprint_held: bool,
    pub lean_left: bool,
    pub lean_right: bool,
    pub fire_pressed: bool,
    pub aim_held: bool,
    pub yaw: f32,              // накопленный yaw мыши
    pub pitch: f32,            // накопленный pitch мыши
}

/// Пружинная камера (Spring Arm) для оружия
#[derive(Component)]
pub struct SpringArm {
    pub offset: Vec3,          // текущее смещение
    pub velocity: Vec3,        // скорость смещения
    pub stiffness: f32,        // 120.0
    pub damping: f32,          // 12.0
    pub target_offset: Vec3,   // куда стремимся
}

/// Состояние "на земле" (результат ground_check)
#[derive(Component, Default)]
pub struct GroundState {
    pub is_grounded: bool,
    pub ground_normal: Vec3,
    pub ground_distance: f32,
    pub surface_material: SurfaceMaterial,
}

/// IK-цели для ног
#[derive(Component)]
pub struct FootIKTargets {
    pub left_target: Vec3,
    pub right_target: Vec3,
    pub left_weight: f32,
    pub right_weight: f32,
}
```

### 2.2. Система движения (movement_system)

**Алгоритм (каждый фиксированный тик, dt = 1/60):**

```rust
fn movement_system(
    time: Res<Time>,
    mut query: Query<(
        &mut Transform,
        &mut Velocity,
        &MovementConfig,
        &InputBuffer,
        &Stance,
        &GroundState,
    )>,
) {
    let dt = time.delta_seconds();
    
    for (mut transform, mut velocity, config, input, stance, ground) in &mut query {
        // 1. Определяем целевую скорость на основе стойки и ввода
        let max_speed = match stance {
            Stance::Sprinting => config.sprint_speed,
            Stance::Crouching => config.crouch_speed,
            Stance::Prone => config.prone_speed,
            Stance::Standing => config.walk_speed,
        };
        
        // 2. Преобразуем ввод из локального пространства в мировое
        let forward = transform.rotation * Vec3::Z;
        let right = transform.rotation * Vec3::X;
        let wish_direction = (forward * input.move_input.y + right * input.move_input.x).normalize_or_zero();
        let wish_speed = wish_direction.length() * max_speed;
        let wish_velocity = wish_direction * wish_speed;
        
        // 3. Применяем ускорение с ограничением (Quake-style strafe, но мягче)
        let accel = if ground.is_grounded { config.ground_accel } else { config.air_accel };
        let current_horizontal = velocity.linear * Vec3::new(1.0, 0.0, 1.0);
        let add_speed = (wish_speed - current_horizontal.dot(wish_direction)).max(0.0);
        let accel_speed = accel.min(add_speed);
        let accel_vec = wish_direction * accel_speed * dt;
        
        velocity.linear += accel_vec;
        
        // 4. Трение (только на земле, против направления движения)
        if ground.is_grounded && velocity.linear.y.abs() < 0.1 {
            let speed = velocity.linear.length();
            if speed > 0.0 {
                let drop = speed.max(config.ground_friction) * dt;
                let new_speed = (speed - drop).max(0.0) / speed;
                velocity.linear *= new_speed;
            }
        } else {
            // Сопротивление воздуха
            velocity.linear *= (1.0 - config.air_drag * dt);
        }
        
        // 5. Гравитация
        if !ground.is_grounded {
            velocity.linear.y += config.gravity * dt;
        }
        
        // 6. Прыжок
        if input.jump_pressed && ground.is_grounded {
            velocity.linear.y = config.jump_velocity;
        }
        
        // 7. Интеграция позиции
        transform.translation += velocity.linear * dt;
        
        // 8. Поворот (yaw от мыши, pitch от мыши, с ограничением)
        transform.rotation *= Quat::from_rotation_y(input.yaw);
        let current_pitch = transform.rotation.to_euler(EulerRot::YXZ).1;
        let new_pitch = (current_pitch + input.pitch).clamp(-1.5, 1.5); // ±86°
        // Применяем pitch через отдельную кватернионную операцию
    }
}
```

**Ключевые моменты:**
- **Инерция:** ускорение ограничено → игрок не стартует мгновенно.
- **Ограниченный air control:** `air_accel` в 5 раз меньше `ground_accel` → прыжки предсказуемы.
- **Quake-style acceleration:** позволяет сохранять скорость при стрейфах, но не даёт бесконечно разгоняться.

### 2.3. Ground check (ground_check_system)

Используем **capsule cast** вниз от центра персонажа:

```rust
fn ground_check_system(
    spatial: Res<SpatialIndex>, // ваш BVH или spatial hash
    mut query: Query<(&Transform, &mut GroundState)>,
) {
    for (transform, mut ground) in &mut query {
        let origin = transform.translation + Vec3::Y * 0.1;
        let direction = Vec3::NEG_Y;
        let max_distance = 1.1; // чуть больше половины высоты капсулы
        
        if let Some(hit) = spatial.cast_capsule(origin, direction, max_distance, CAPSULE_RADIUS) {
            ground.is_grounded = true;
            ground.ground_normal = hit.normal;
            ground.ground_distance = hit.distance;
            ground.surface_material = hit.material;
        } else {
            ground.is_grounded = false;
        }
    }
}
```

**Оптимизация:** `SpatialIndex` должен быть **batched**. Все capsule cast'ы собираются в один запрос к BVH, который обходит дерево один раз.

### 2.4. Spring Arm для камеры (camera_spring_system)

Формула пружины (critically damped spring):

```
F = -k * x - c * v
a = F / m
v += a * dt
x += v * dt
```

```rust
fn camera_spring_system(time: Res<Time>, mut query: Query<(&mut SpringArm, &InputBuffer)>) {
    let dt = time.delta_seconds();
    for (mut spring, input) in &mut query {
        // Обновляем target_offset на основе наклона, спринта и т.д.
        spring.target_offset = compute_target_offset(input);
        
        // Spring-damper
        let displacement = spring.offset - spring.target_offset;
        let spring_force = -spring.stiffness * displacement;
        let damping_force = -spring.damping * spring.velocity;
        let acceleration = spring_force + damping_force; // m = 1
        
        spring.velocity += acceleration * dt;
        spring.offset += spring.velocity * dt;
    }
}
```

**Почему это работает:** когда игрок резко поворачивается, `target_offset` меняется мгновенно, но `offset` догоняет его плавно → оружие "отстаёт" от камеры → ощущение веса.

### 2.5. Foot IK

Используем **FABRIK** (Forward And Backward Reaching Inverse Kinematics) — быстрый и стабильный:

```rust
fn foot_ik_system(
    spatial: Res<SpatialIndex>,
    mut query: Query<(&Transform, &mut FootIKTargets)>,
) {
    for (transform, mut ik) in &mut query {
        // Raycast вниз от каждой ноги
        let left_origin = transform.translation + transform.rotation * LEFT_FOOT_OFFSET;
        let right_origin = transform.translation + transform.rotation * RIGHT_FOOT_OFFSET;
        
        if let Some(hit) = spatial.raycast(left_origin, Vec3::NEG_Y, 1.5) {
            ik.left_target = hit.point;
            ik.left_weight = ik.left_weight.lerp(1.0, 0.2); // плавное появление
        } else {
            ik.left_weight = ik.left_weight.lerp(0.0, 0.2);
        }
        // Аналогично для правой ноги
    }
}
```

Результат передаётся в систему анимации, которая модифицирует кости скелета.

---

## Часть 3. Стрельба и баллистика

### 3.1. Компоненты

```rust
/// Конфигурация оружия (из RON)
#[derive(Component, Clone)]
pub struct WeaponConfig {
    pub fire_rate: f32,              // выстрелов в минуту
    pub damage: f32,                 // базовый урон
    pub damage_falloff: DamageFalloff, // кривая падения урона по дистанции
    pub headshot_mult: f32,          // 4.0
    pub limb_mult: f32,              // 0.7
    pub range: f32,                  // максимальная дальность, м
    pub muzzle_velocity: f32,       // м/с (для баллистики)
    pub projectile_drag: f32,       // коэффициент сопротивления воздуха
    pub vertical_recoil: Vec2,      // (min, max) угол за выстрел
    pub horizontal_recoil: Vec2,    // (min, max)
    pub recoil_recovery: f32,       // скорость возврата
    pub bloom_per_shot: f32,        // расширение конуса за выстрел
    pub bloom_decay: f32,           // скорость сужения
    pub max_bloom: f32,             // максимальный конус
    pub penetration: PenetrationProfile,
}

/// Профиль пробития материалов
#[derive(Clone)]
pub struct PenetrationProfile {
    pub base_penetration: f32,      // мм эквивалента стали
    pub damage_loss_per_mm: f32,    // сколько урона теряется на мм
}

/// Состояние отдачи (визуальное + статистическое)
#[derive(Component, Default)]
pub struct RecoilState {
    pub visual_pitch: f32,          // текущий визуальный питч
    pub visual_yaw: f32,
    pub visual_velocity: Vec2,      // скорость возврата
    pub statistical_bloom: f32,     // текущий радиус конуса разброса (в радианах)
    pub shots_fired: u32,           // для паттернов отдачи
    pub time_since_last_shot: f32,
}

/// Маркер hitscan-выстрела (для однокадровой обработки)
#[derive(Component)]
pub struct HitscanShot {
    pub origin: Vec3,
    pub direction: Vec3,
    pub remaining_penetration: f32,
    pub current_damage: f32,
    pub hit_entities: SmallVec<[Entity; 4]>, // чтобы не пробить одну цель дважды
}

/// Результат попадания
#[derive(Component)]
pub struct HitResult {
    pub entity: Entity,
    pub point: Vec3,
    pub normal: Vec3,
    pub bone: HitBone,
    pub damage_dealt: f32,
    pub penetrated: bool,
}

#[derive(Clone, Copy)]
pub enum HitBone { Head, Torso, LeftArm, RightArm, LeftLeg, RightLeg }
```

### 3.2. Система стрельбы (fire_system)

```rust
fn fire_system(
    time: Res<Time>,
    mut commands: Commands,
    mut query: Query<(
        Entity,
        &Transform,
        &WeaponConfig,
        &mut RecoilState,
        &InputBuffer,
    )>,
) {
    let dt = time.delta_seconds();
    for (entity, transform, config, mut recoil, input) in &mut query {
        recoil.time_since_last_shot += dt;
        let fire_interval = 60.0 / config.fire_rate;
        
        if input.fire_pressed && recoil.time_since_last_shot >= fire_interval {
            // 1. Вычисляем направление выстрела с учётом разброса
            let base_dir = transform.rotation * Vec3::Z;
            let bloom_offset = sample_bloom_disk(recoil.statistical_bloom); // случайная точка в круге
            let shot_dir = (base_dir + bloom_offset).normalize();
            
            // 2. Применяем визуальную отдачу
            let v_recoil = config.vertical_recoil;
            let h_recoil = config.horizontal_recoil;
            recoil.visual_pitch += rand_range(v_recoil.x, v_recoil.y);
            recoil.visual_yaw += rand_range(h_recoil.x, h_recoil.y);
            
            // 3. Увеличиваем bloom
            recoil.statistical_bloom = (recoil.statistical_bloom + config.bloom_per_shot)
                .min(config.max_bloom);
            
            // 4. Создаём entity выстрела для ballistic_system
            commands.spawn(HitscanShot {
                origin: transform.translation + transform.rotation * Vec3::new(0.0, -0.1, 0.5),
                direction: shot_dir,
                remaining_penetration: config.penetration.base_penetration,
                current_damage: config.damage,
                hit_entities: SmallVec::new(),
            });
            
            recoil.time_since_last_shot = 0.0;
            recoil.shots_fired += 1;
        }
    }
}
```

### 3.3. Баллистическая система (ballistic_system)

**Вариант A: Hitscan с симуляцией падения пули (как в BBR).**

Быстро, но требует итеративного raycast'а по сегментам параболы:

```rust
fn ballistic_system(
    spatial: Res<SpatialIndex>,
    mut commands: Commands,
    shots: Query<(Entity, &HitscanShot)>,
    mut hit_results: WriteBuffer<HitResult>,
) {
    for (shot_entity, shot) in &shots {
        let mut origin = shot.origin;
        let mut direction = shot.direction;
        let mut remaining_pen = shot.remaining_penetration;
        let mut damage = shot.current_damage;
        let mut traveled = 0.0;
        let mut hit_entities = shot.hit_entities.clone();
        
        // Итерируем по сегментам (каждые 2 метра)
        while traveled < MAX_RANGE && remaining_pen > 0.0 && damage > 0.0 {
            let segment_length = 2.0;
            
            // Считаем падение пули на этом сегменте (упрощённая баллистика)
            let time_to_segment = segment_length / MUZZLE_VELOCITY;
            let drop = 0.5 * GRAVITY * time_to_segment * time_to_segment;
            let segment_end = origin + direction * segment_length + Vec3::NEG_Y * drop;
            
            // Применяем drag
            let drag_factor = (1.0 - PROJECTILE_DRAG).powf(time_to_segment);
            let new_direction = (direction * drag_factor + Vec3::NEG_Y * drop).normalize();
            
            // Raycast сегмента
            if let Some(hit) = spatial.raycast(origin, new_direction, segment_length) {
                // Проверяем, что это не та же цель
                if hit_entities.contains(&hit.entity) {
                    origin = hit.point + new_direction * 0.01;
                    traveled += hit.distance;
                    continue;
                }
                
                // Определяем, что мы пробили: материал или существо
                match hit.kind {
                    HitKind::Material(mat) => {
                        let thickness = hit.thickness_mm;
                        let pen_cost = mat.hardness * thickness;
                        if remaining_pen >= pen_cost {
                            // Пробили — теряем урон и пробивную способность
                            remaining_pen -= pen_cost;
                            damage *= (1.0 - mat.damage_loss_per_mm * thickness);
                            origin = hit.point + new_direction * 0.01;
                            traveled += hit.distance;
                            // Спавним decal входа и выхода
                        } else {
                            // Не пробили — спавним decal, пуля остановилась
                            break;
                        }
                    }
                    HitKind::Entity(target) => {
                        let bone_mult = bone_multiplier(hit.bone);
                        let final_damage = damage * bone_mult;
                        hit_results.push(HitResult {
                            entity: target,
                            point: hit.point,
                            normal: hit.normal,
                            bone: hit.bone,
                            damage_dealt: final_damage,
                            penetrated: false,
                        });
                        break; // Пуля остановилась в цели
                    }
                }
            } else {
                // Ничего не попали — летим дальше
                origin = segment_end;
                direction = new_direction;
                traveled += segment_length;
            }
        }
        
        commands.entity(shot_entity).despawn();
    }
}
```

**Вариант B: Физические снаряды (Projectile-based).**

Если нужна настоящая баллистика (как в Arma), каждый снаряд — отдельная entity с `Transform`, `Velocity`, `Mass`. Система `projectile_system` интегрирует движение с учётом drag и Magnus effect. **Медленнее**, но точнее. Для 254 игроков с автоматической стрельбой — **не рекомендуется**.

**Рекомендация:** Используйте **Вариант A** для стрелкового оружия, **Вариант B** только для гранат, РПГ, ракет.

### 3.4. Система разброса (spread_system)

```rust
fn spread_system(time: Res<Time>, mut query: Query<(&WeaponConfig, &mut RecoilState)>) {
    let dt = time.delta_seconds();
    for (config, mut recoil) in &mut query {
        // Bloom сужается экспоненциально, когда игрок не стреляет
        if recoil.time_since_last_shot > 0.05 {
            recoil.statistical_bloom *= (-config.bloom_decay * dt).exp();
            if recoil.statistical_bloom < 0.001 {
                recoil.statistical_bloom = 0.0;
            }
        }
    }
}

/// Равномерное распределение точек в круге (не в квадрате!)
fn sample_bloom_disk(radius: f32) -> Vec3 {
    let r = radius * rng.gen::<f32>().sqrt(); // sqrt для равномерности
    let theta = rng.gen::<f32>() * TAU;
    Vec3::new(r * theta.cos(), r * theta.sin(), 0.0)
}
```

### 3.5. Система подавления (suppression_system)

```rust
fn suppression_system(
    mut query: Query<(&Transform, &mut SuppressionState)>,
    shots: Query<&HitscanShot>,
) {
    for shot in &shots {
        for (target_transform, mut suppression) in &mut query {
            // Расстояние от траектории пули до головы цели
            let to_head = target_transform.translation + HEAD_OFFSET - shot.origin;
            let projection = to_head.dot(shot.direction);
            let closest_point = shot.origin + shot.direction * projection;
            let distance = (target_transform.translation + HEAD_OFFSET - closest_point).length();
            
            if distance < SUPPRESSION_RADIUS && projection > 0.0 {
                let intensity = 1.0 - (distance / SUPPRESSION_RADIUS);
                suppression.accumulated += intensity * SUPPRESSION_GAIN;
            }
        }
    }
}
```

`SuppressionState.accumulated` затем используется для:
- Увеличения `statistical_bloom`
- Применения DoF blur в rendering
- Приглушения звуков (через audio bus gain)

---

## Часть 4. Сетевая модель

### 4.1. Архитектура

```
[Клиент A] ──┐
[Клиент B] ──┼── [Сервер] ── authoritative simulation
[Клиент C] ──┘        │
                      └── snapshots (16-20 Hz) → клиентам
```

### 4.2. Client-Side Prediction + Reconciliation

На клиенте:
1. Локальный игрок симулируется **немедленно** (без ожидания сервера).
2. Каждый ввод сохраняется в `InputBuffer` с номером тика.
3. При получении серверного снапшота — сверяем позицию.
4. Если разошлись — **откатываем** к серверной позиции и **переигрываем** все несохранённые тики.

```rust
// Компонент для локального игрока
#[derive(Component)]
pub struct PredictedState {
    pub confirmed_tick: u32,
    pub input_history: VecDeque<(u32, InputBuffer)>, // ring buffer, 128 тиков
    pub state_history: VecDeque<(u32, Transform, Velocity)>,
}

fn reconciliation_system(
    mut local_player: Query<(&mut Transform, &mut Velocity, &mut PredictedState)>,
    snapshots: Res<ServerSnapshots>,
) {
    if let Some(snapshot) = snapshots.latest() {
        let mut player = local_player.single_mut();
        let (mut transform, mut velocity, mut predicted) = player;
        
        // Откатываемся к подтверждённому состоянию
        if let Some(confirmed) = predicted.state_history.iter().find(|(t, _, _)| *t == snapshot.tick) {
            *transform = confirmed.1;
            *velocity = confirmed.2;
            
            // Переигрываем все неподтверждённые тики
            for (tick, input) in predicted.input_history.iter()
                .filter(|(t, _)| *t > snapshot.tick) 
            {
                simulate_one_tick(&mut transform, &mut velocity, input);
            }
        }
    }
}
```

### 4.3. Lag Compensation (Rewind)

На **сервере** при получении хита от клиента:

```rust
fn server_handle_hit(
    client_tick: u32,
    shot_origin: Vec3,
    shot_direction: Vec3,
    mut world_state: ResMut<WorldStateHistory>,
) {
    // Отматываем мир на client_tick назад
    let historical_state = world_state.get(client_tick);
    
    // Делаем raycast в историческом состоянии
    let hit = historical_state.spatial.raycast(shot_origin, shot_direction, MAX_RANGE);
    
    if let Some(target) = hit {
        // Применяем урон к ТЕКУЩЕМУ состоянию (не историческому!)
        apply_damage(target.entity, hit.damage_dealt);
    }
}
```

**Хранение истории:** ring buffer из 256 тиков. Каждый тик — снимок `Transform` всех игроков + spatial index.

### 4.4. Interpolation для других игроков

На клиенте другие игроки **не предсказываются**, а **интерполируются** между двумя последними снапшотами:

```rust
fn interpolation_system(
    time: Res<Time>,
    snapshots: Res<ServerSnapshots>,
    mut query: Query<(&mut Transform, &InterpolationBuffer)>,
) {
    let render_time = time.elapsed_seconds() - INTERPOLATION_DELAY; // 100 мс
    
    for (mut transform, buffer) in &mut query {
        let (snap_a, snap_b) = snapshots.bracket(render_time);
        let t = (render_time - snap_a.time) / (snap_b.time - snap_a.time);
        
        transform.translation = snap_a.translation.lerp(snap_b.translation, t);
        transform.rotation = snap_a.rotation.slerp(snap_b.rotation, t);
    }
}
```

---

## Часть 5. Оптимизации производительности

### 5.1. Batched raycasts

**Никогда** не делайте raycast в цикле по игрокам. Собирайте запросы и обрабатывайте их одним проходом по BVH:

```rust
fn ballistic_system(
    spatial: Res<SpatialIndex>,
    shots: Query<&HitscanShot>,
) {
    // Собираем все запросы
    let mut queries: Vec<RaycastQuery> = shots.iter().map(|s| s.into()).collect();
    
    // Один обход BVH на все запросы
    spatial.batch_raycast(&mut queries);
    
    // Обрабатываем результаты
    for (shot, result) in shots.iter().zip(queries) {
        // ...
    }
}
```

### 5.2. Spatial Index

Используйте **Dynamic BVH** (bvh crate) или **grid-based spatial hash** для статической геометрии + **separate broadphase** для динамических объектов (игроки).

Для карты 4x4 км с разрушаемостью — **chunked grid** (чанки 64x64 м), каждый чанк — свой BVH.

### 5.3. Параллелизм

Bevy автоматически распараллеливает системы. Но внутри систем используйте `ParallelIterator`:

```rust
fn movement_system(
    time: Res<Time>,
    mut query: Query<(/* ... */)>,
    par_query: ParamSet</* ... */>, // для мутабельных параллельных запросов
) {
    // Bevy сам распараллелит, если нет конфликтов
}
```

### 5.4. LOD для анимаций и IK

- Игроки дальше 50 м — **no IK**, только root motion.
- Дальше 150 м — **no animation**, просто капсула.
- Дальше 300 м — **cull** (не рендерить, но симулировать).

### 5.5. Memory layout

Компоненты должны быть **Copy** и **маленькими**. Избегайте:
- `String` → используйте `Handle<StringId>` или `&'static str`
- `Vec<T>` в компонентах → используйте `Arc<[T]>` или индексы в глобальном ресурсе
- `Box<dyn Trait>` → используйте enum с вариантами

---

## Часть 6. Тестирование

### 6.1. Unit tests для математики

```rust
#[test]
fn test_spring_damper_converges() {
    let mut spring = SpringArm { offset: Vec3::X, velocity: Vec3::ZERO, /* ... */ };
    for _ in 0..100 {
        update_spring(&mut spring, 1.0/60.0);
    }
    assert!(spring.offset.length() < 0.001);
}

#[test]
fn test_bloom_sampling_uniform() {
    // Property-based test: точки должны равномерно покрывать круг
}
```

### 6.2. Deterministic replay

Записывайте **все входы** + seed RNG. Должна быть возможность воспроизвести матч бит-в-бит. Это ваш главный инструмент отладки и основа для античита.

### 6.3. Performance benchmarks

```rust
#[bench]
fn bench_1000_raycast(b: &mut Bencher) {
    let spatial = build_test_spatial();
    b.iter(|| {
        let mut queries = generate_1000_rays();
        spatial.batch_raycast(&mut queries);
    });
}
```

Целевые метрики:
- 254 игрока × 60 Hz = 15240 симуляций/сек
- Баллистика: < 2 мс на тик для 500 одновременных пуль
- Ground check: < 1 мс на тик

---

## Часть 7. Порядок реализации (Roadmap)

1. **Неделя 1:** Базовое движение (WASD + прыжок + гравитация) в пустой сцене. Без анимаций.
2. **Неделя 2:** Ground check, стойки (crouch/prone), инерция.
3. **Неделя 3:** Spring arm для камеры, weapon sway.
4. **Неделя 4:** Базовая стрельба (hitscan без баллистики).
5. **Неделя 5:** Баллистика с падением, пробитие материалов.
6. **Неделя 6:** Отдача (визуальная + статистическая), bloom.
7. **Неделя 7:** Foot IK, lean.
8. **Неделя 8:** Suppression, hit markers, decals.
9. **Неделя 9-10:** Сетевой код (client prediction, reconciliation).
10. **Неделя 11-12:** Lag compensation, interpolation.
11. **Неделя 13+:** Оптимизации, batched raycasts, spatial index.

---

## Ключевые ссылки для исполнителя

- **Quake movement:** [https://www.quakewiki.net/arch/movement/](https://www.quakewiki.net/arch/movement/) — основа инерции и air control.
- **Frostbite bloom model:** GDC 2012, "I'm Feeling Lucky: Randomness in Battlefield 3".
- **Spring-damper:** [https://blog.winter.dev/articles/spring-damper/](https://blog.winter.dev/articles/spring-damper/)
- **Client-side prediction:** Gabriel Gambetta's series: [https://www.gabrielgambetta.com/client-side-prediction.html](https://www.gabrielgambetta.com/client-side-prediction.html)
- **BVH в Rust:** crate `bvh` ([https://crates.io/crates/bvh](https://crates.io/crates/bvh))
- **Bevy ECS patterns:** [https://bevy-cheatbook.github.io/](https://bevy-cheatbook.github.io/)

---

**Финальный совет исполнителю:** не пытайтесь сделать всё сразу. Сначала добейтесь, чтобы в пустой серой комнате было **приятно** стрелять и бегать. Если базовое ощущение не работает — никакая баллистика и сетевой код это не спасут. Итерируйте: записывайте геймплей, смотрите, слушайте, правьте цифры. Реализм — это не физическая точность, а **ощущение веса и отзывчивости**.
